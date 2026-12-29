/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Once;

use anyhow::anyhow;
use dupe::Dupe;
use pyrefly_build::handle::Handle;
use pyrefly_build::handle::ImporterEnvironment;
use pyrefly_build::module_resolver::DirEntryCache;
use pyrefly_config::config::ConfigFile;
use pyrefly_config::config::ConfigSource;
use pyrefly_config::config::ImportLookupPathPart;
use pyrefly_config::error_kind::ErrorKind;
use pyrefly_config::finder::ConfigError;
use pyrefly_config::finder::ConfigFinder;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::module_path::ModuleStyle;
use pyrefly_util::arc_id::ArcId;
use pyrefly_util::locked_map::LockedMap;
use vec1::Vec1;
use vec1::vec1;

use crate::error::context::ErrorContext;
use crate::module::finder::FindImportOptions;
use crate::module::finder::ImportLookupMode;
use crate::module::finder::ImportReplacementPolicy;
use crate::module::finder::find_import;
use crate::module::finder::find_import_with_mode;
use crate::module::finder::suggest_stdlib_import;
use crate::state::state::TransactionTimingCounters;

#[derive(Debug, Clone, Dupe, PartialEq, Eq)]
pub(crate) enum FindError {
    /// This module resolved only through the fallback search path heuristic.
    FallbackSearchPathRelativeImport(ModuleName),
    /// This module could not be found, and we should emit an error
    MissingImport(ModuleName, Arc<Vec1<String>>),
    /// This import could not be found, but the user configured it to be ignored
    Ignored,
    /// We found stubs, but no source files were found. This means it's likely stubs
    /// are installed for a project, but the library is not actually importable
    MissingSource(ModuleName),
    /// We have the source files, but do not have the stubs. In this case we should send
    /// a message to the user which will allow them to install the stubs for the package.
    /// The string will hold the name of the pip package that we will tell the user to install.
    UntypedImport(ModuleName, Arc<String>),
    /// An installed library lacks type information, with no known stubs package to recommend.
    UntypedImportNoStubs(ModuleName),
    /// This is the condition where we are using stubs but we do not have the source files
    MissingSourceForStubs(ModuleName),
}

impl FindError {
    pub(crate) fn missing_import(err: anyhow::Error, module: ModuleName) -> Self {
        Self::MissingImport(module, Arc::new(vec1![format!("{err:#}")]))
    }

    pub(crate) fn import_lookup_path(
        path: Vec<ImportLookupPathPart>,
        module: ModuleName,
        config_source: &ConfigSource,
    ) -> FindError {
        let config_suffix = match config_source {
            ConfigSource::File(p) => format!(" (from config in `{}`)", p.display()),
            ConfigSource::PythonToolMarker(p) | ConfigSource::Marker(p) => {
                format!(
                    " (from default config for project root marked by `{}`)",
                    p.display()
                )
            }
            ConfigSource::FailedParse(p) => {
                format!(
                    " (from default config for `{}` which failed to parse)",
                    p.display()
                )
            }
            _ => "".to_owned(),
        };
        let nonempty_paths = path
            .iter()
            .filter_map(|path| {
                if path.is_empty() {
                    None
                } else {
                    Some(format!("{path}"))
                }
            })
            .collect::<Vec<_>>();
        let mut explanation = vec1![if nonempty_paths.is_empty() {
            format!("No search path or site package path{config_suffix}")
        } else {
            format!("Looked in these locations{config_suffix}:")
        }];
        explanation.extend(nonempty_paths);
        FindError::MissingImport(module, Arc::new(explanation))
    }

    pub(crate) fn display(&self) -> (Option<Box<dyn Fn() -> ErrorContext + '_>>, Vec1<String>) {
        match self {
            Self::FallbackSearchPathRelativeImport(module) => (
                None,
                vec1![
                    format!(
                        "Import `{module}` was resolved relative to the importing file because it was not found on the search path or the site package path"
                    ),
                    "Add the module to the search path/site package path, or use an explicit relative/fully qualified import"
                        .to_owned(),
                ],
            ),
            Self::MissingImport(module, err) => {
                let mut lines = (**err).clone();
                // Compute suggestion lazily at display time, using global cache
                if let Some(suggested) = suggest_stdlib_import(*module) {
                    lines.insert(0, format!("Did you mean `{suggested}`?"));
                }
                (
                    Some(Box::new(|| ErrorContext::ImportNotFound(*module))),
                    lines,
                )
            }
            Self::Ignored => (None, vec1!["Ignored import".to_owned()]),
            Self::MissingSource(module) => (
                None,
                vec1![format!(
                    "Found stubs for `{module}`, but no source. This means it's likely not \
                    installed/unimportable."
                )],
            ),
            Self::MissingSourceForStubs(module) => (
                None,
                vec1![format!(
                    "Stubs for `{module}` are bundled with Pyrefly but the source files for the package are not found."
                )],
            ),
            Self::UntypedImport(source_package, stubs_package) => (
                Some(Box::new(|| ErrorContext::ImportNotTyped(*source_package))),
                vec1![format!("Hint: install the `{stubs_package}` package")],
            ),
            Self::UntypedImportNoStubs(module) => (
                None,
                vec1![format!(
                    "Module `{module}` has no type stubs or `py.typed` marker"
                )],
            ),
        }
    }

    pub(crate) fn kind(&self) -> Option<ErrorKind> {
        match self {
            Self::FallbackSearchPathRelativeImport(..) => {
                Some(ErrorKind::FallbackSearchPathRelativeImport)
            }
            Self::MissingImport(..) => Some(ErrorKind::MissingImport),
            Self::MissingSource(..) => Some(ErrorKind::MissingSource),
            Self::MissingSourceForStubs(..) => Some(ErrorKind::MissingSourceForStubs),
            Self::UntypedImport(..) => Some(ErrorKind::UntypedImport),
            Self::UntypedImportNoStubs(..) => Some(ErrorKind::UntypedImportNoStubs),
            Self::Ignored => None,
        }
    }
}

#[derive(Debug, Clone, Dupe, PartialEq, Eq)]
pub(crate) struct Finding<T> {
    pub(crate) finding: T,
    pub(crate) error: Option<FindError>,
}

/// Result of an attempt to find a module
#[derive(Debug, Clone, Dupe, PartialEq, Eq)]
pub(crate) enum FindingOrError<T> {
    /// Information about a found module. May have a non-fatal error attached.
    Finding(Finding<T>),
    /// A fatal error that prevented us from finding a module.
    Error(FindError),
}

impl<T> FindingOrError<T> {
    pub(crate) fn new_finding(finding: T) -> Self {
        Self::Finding(Finding {
            finding,
            error: None,
        })
    }

    pub(crate) fn finding(self) -> Option<T> {
        match self {
            Self::Finding(finding) => Some(finding.finding),
            Self::Error(_) => None,
        }
    }

    pub(crate) fn error(self) -> Option<FindError> {
        match self {
            Self::Finding(Finding { error, finding: _ }) => error,
            Self::Error(error) => Some(error),
        }
    }

    pub(crate) fn map<T2>(self, f: impl FnOnce(T) -> T2) -> FindingOrError<T2> {
        match self {
            Self::Finding(Finding { finding, error }) => FindingOrError::Finding(Finding {
                finding: f(finding),
                error,
            }),
            Self::Error(e) => FindingOrError::Error(e),
        }
    }

    pub(crate) fn with_error(self, error: FindError) -> Self {
        match self {
            Self::Finding(x) if x.error.is_none() => Self::Finding(Finding {
                finding: x.finding,
                error: Some(error),
            }),
            x => x,
        }
    }

    pub(crate) fn with_error_opt(self, error: Option<FindError>) -> Self {
        if let Some(error) = error {
            self.with_error(error)
        } else {
            self
        }
    }

    pub(crate) fn from_error_opt(error: Option<FindError>) -> Self {
        Self::Error(error.unwrap_or(FindError::Ignored))
    }
}

#[derive(Debug)]
pub(crate) struct LoaderFindCache {
    config: ArcId<ConfigFile>,
    /// Report unresolved Django model modules once per import-resolution configuration.
    django_model_modules_checked: Once,
    /// When true, all import resolution steps are origin-independent: no
    /// source_db, no sub_configs, and fallback_search_path is not
    /// DirectoryRelative. This lets us cache every module by ModuleName
    /// alone instead of (ModuleName, Option<ModulePath>).
    is_origin_independent: bool,
    cache: LockedMap<
        (ModuleName, Option<ModulePath>),
        (FindingOrError<ModulePath>, Arc<Vec<PathBuf>>),
    >,
    // If a python executable module (excludes .pyi) exists and differs from the imported python module, store it here
    // The `bool` in this key and the next records whether the lookup searched the interpreter's
    // standard library.
    executable_cache: LockedMap<(ModuleName, Option<ModulePath>, bool), Option<ModulePath>>,
    replaced_source_cache: LockedMap<
        (
            ModuleName,
            Option<ModulePath>,
            ModuleStyle,
            Option<ModuleStyle>,
            bool,
        ),
        FindingOrError<ModulePath>,
    >,
    /// Shared with every other loader of the state. See `StateData::dir_cache`.
    dir_cache: Arc<DirEntryCache>,
}

impl LoaderFindCache {
    /// A loader that resolves imports with `config`, but in `environment` rather than `config`'s
    /// own, if one is given.
    pub(crate) fn new_in_environment(
        config: &ArcId<ConfigFile>,
        environment: Option<ImporterEnvironment>,
        dir_cache: Arc<DirEntryCache>,
    ) -> Self {
        let Some(environment) = environment else {
            return Self::new(config.dupe(), dir_cache);
        };
        // Clear the paths queried from the interpreter as well, so that `site_package_path()`
        // is exactly the environment's.
        let mut config = ConfigFile::clone(config);
        config.python_environment.site_package_path =
            Some(environment.site_package_path().to_vec());
        config
            .python_environment
            .interpreter_site_package_path
            .clear();
        config.python_environment.interpreter_editable_path.clear();
        Self::new(ArcId::new(config), dir_cache)
    }

    pub(crate) fn new(config: ArcId<ConfigFile>, dir_cache: Arc<DirEntryCache>) -> Self {
        // When no config feature uses origin, all import resolutions produce
        // the same result regardless of which file is importing. We can then
        // cache by ModuleName alone, reducing millions of cache entries
        // (112K files × thousands of modules) to just thousands.
        let is_origin_independent = config.source_db.is_none()
            && config.sub_configs.is_empty()
            && !config.fallback_search_path.depends_on_importing_file();
        Self {
            config,
            django_model_modules_checked: Once::new(),
            is_origin_independent,
            cache: Default::default(),
            executable_cache: Default::default(),
            replaced_source_cache: Default::default(),
            dir_cache,
        }
    }

    pub(crate) fn check_django_model_modules(
        &self,
        config_finder: &ConfigFinder,
        origin: &ModulePath,
    ) {
        self.django_model_modules_checked.call_once(|| {
            let errors = self
                .config
                .django_model_modules
                .iter()
                .filter(|module| {
                    self.find_import(**module, Some(origin), None)
                        .finding()
                        .is_none()
                })
                .map(|module| {
                    let context = self
                        .config
                        .source
                        .root_from_file()
                        .map(|root| format!(" (config root `{}`)", root.display()))
                        .unwrap_or_default();
                    ConfigError::warn(anyhow!(
                        "Cannot resolve module `{module}` listed in `django-model-modules`{context}"
                    ))
                });
            config_finder.add_errors(errors.collect());
        });
    }

    /// Find source for a configured replacement without changing other import lookups.
    pub(crate) fn find_import_including_replaced(
        &self,
        module: ModuleName,
        origin: Option<&ModulePath>,
        preferred_style: ModuleStyle,
        fallback_style: Option<ModuleStyle>,
        include_interpreter_stdlib: bool,
        timing: Option<&TransactionTimingCounters>,
    ) -> FindingOrError<ModulePath> {
        let regular = match preferred_style {
            ModuleStyle::Executable => self.find_import_prefer_executable(
                module,
                origin,
                include_interpreter_stdlib,
                timing,
            ),
            ModuleStyle::Interface => self.find_import(module, origin, timing),
        };
        if !matches!(regular.dupe().error(), Some(FindError::Ignored))
            || !self.config.replace_imports_with_any(origin, module)
        {
            return regular;
        }

        let effective_origin = if self.is_origin_independent {
            None
        } else {
            origin.cloned()
        };
        let key = (
            module.dupe(),
            effective_origin,
            preferred_style,
            fallback_style,
            include_interpreter_stdlib,
        );
        let source = self
            .replaced_source_cache
            .ensure(&key, || {
                let find = |style| {
                    find_import_with_mode(
                        &self.config,
                        module,
                        ImportLookupMode::Style {
                            style,
                            replacement_policy: ImportReplacementPolicy::Bypass,
                            include_interpreter_stdlib,
                        },
                        FindImportOptions {
                            origin,
                            timing,
                            ..FindImportOptions::new(&self.dir_cache)
                        },
                    )
                };
                match find(preferred_style) {
                    finding @ FindingOrError::Finding(_) => finding,
                    FindingOrError::Error(error) => {
                        fallback_style.map_or(FindingOrError::Error(error), find)
                    }
                }
            })
            .0
            .dupe();
        match source {
            finding @ FindingOrError::Finding(_) => finding,
            FindingOrError::Error(_) => regular,
        }
    }

    pub(crate) fn find_import_prefer_executable(
        &self,
        module: ModuleName,
        origin: Option<&ModulePath>,
        include_interpreter_stdlib: bool,
        timing: Option<&TransactionTimingCounters>,
    ) -> FindingOrError<ModulePath> {
        let key = (module.dupe(), origin.cloned(), include_interpreter_stdlib);
        match self.executable_cache.get(&key) {
            Some(Some(module)) => FindingOrError::new_finding(module.dupe()),
            Some(None) => self.find_import(module, origin, timing),
            None => {
                match find_import_with_mode(
                    &self.config,
                    module,
                    ImportLookupMode::Style {
                        style: ModuleStyle::Executable,
                        replacement_policy: ImportReplacementPolicy::Respect,
                        include_interpreter_stdlib,
                    },
                    FindImportOptions {
                        origin,
                        timing,
                        ..FindImportOptions::new(&self.dir_cache)
                    },
                ) {
                    FindingOrError::Finding(import) => {
                        self.executable_cache
                            .insert(key, Some(import.finding.dupe()));
                        FindingOrError::Finding(import)
                    }
                    FindingOrError::Error(_) => {
                        self.executable_cache.insert(key, None);
                        self.find_import(module, origin, timing)
                    }
                }
            }
        }
    }

    pub(crate) fn find_import(
        &self,
        module: ModuleName,
        origin: Option<&ModulePath>,
        timing: Option<&TransactionTimingCounters>,
    ) -> FindingOrError<ModulePath> {
        // When all resolution steps are origin-independent, use None as the
        // cache key. This reduces entries from O(files × modules) to O(modules).
        let effective_origin = if self.is_origin_independent {
            None
        } else {
            origin.cloned()
        };

        // Fast path: if origin is Some, check (module, None) first for
        // previously-promoted bundled results that resolve identically
        // regardless of origin.
        if effective_origin.is_some()
            && let Some(cached) = self.cache.get(&(module.dupe(), None))
        {
            return cached.0.dupe();
        }

        let result = self
            .cache
            .ensure(&(module.dupe(), effective_origin.clone()), || {
                let phantom_paths = Vec::new();
                let result = find_import(
                    &self.config,
                    module,
                    FindImportOptions {
                        origin,
                        timing,
                        ..FindImportOptions::new(&self.dir_cache)
                    },
                );
                (result, Arc::new(phantom_paths))
            })
            .0
            .0
            .dupe();

        // Promote bundled modules to (module, None) so future lookups from
        // other origins hit the cache without redundant resolution.
        if effective_origin.is_some()
            && let FindingOrError::Finding(ref import) = result
            && import.finding.is_bundled()
        {
            self.cache
                .insert((module, None), (result.dupe(), Arc::new(Vec::new())));
        }

        result
    }

    /// Find the module that `module` names when `importer` imports it. An importer that ignores
    /// import replacements finds the source of a replaced module.
    pub(crate) fn find_import_from(
        &self,
        module: ModuleName,
        importer: &Handle,
        timing: Option<&TransactionTimingCounters>,
    ) -> FindingOrError<ModulePath> {
        let origin = importer.path();
        let regular = self.find_import(module, Some(origin), timing);
        if !importer.ignore_import_replacements() || !matches!(regular, FindingOrError::Error(_)) {
            return regular;
        }
        find_import_with_mode(
            &self.config,
            module,
            ImportLookupMode::TypeCheckingBypass,
            FindImportOptions {
                origin: Some(origin),
                timing,
                ..FindImportOptions::new(&self.dir_cache)
            },
        )
    }

    /// The key of the module that `module` resolves to at `path` when imported from the module with
    /// key `importer`. The module beneath a partial shape-stub file keeps the name of the module
    /// that it is beneath, and its key records the partial file, which is what that name resolves
    /// to from `importer`. In turn, the module beneath refers to the partial file recorded in its key
    /// by the name they share.
    pub(crate) fn import_key(
        &self,
        module: ModuleName,
        path: &ModulePath,
        importer: ModuleKey,
        timing: Option<&TransactionTimingCounters>,
    ) -> ModuleKey {
        if module == importer.name()
            && let Some(overlay) = importer.overlay()
        {
            return ModuleKey::new(module, overlay);
        }
        let Some(name) = module.strip_upstream() else {
            return ModuleKey::new(module, path);
        };
        match self
            .find_import(name, Some(importer.path()), timing)
            .finding()
        {
            Some(overlay) if overlay != *path => ModuleKey::upstream(name, path, &overlay),
            // Without shape stubs, or if `name` has none, the module beneath is the module itself.
            _ => ModuleKey::new(name, path),
        }
    }

    pub(crate) fn find_import_for_tensor_shapes(
        &self,
        origin: Option<&ModulePath>,
        timing: Option<&TransactionTimingCounters>,
    ) -> FindingOrError<ModulePath> {
        let module = ModuleName::from_str("shape_extensions");
        if self.can_cache_missing_shape_extensions_independent_of_origin(module) {
            self.find_import(module, None, timing)
        } else {
            self.find_import(module, origin, timing)
        }
    }

    fn can_cache_missing_shape_extensions_independent_of_origin(&self, module: ModuleName) -> bool {
        self.config
            .source_db
            .as_ref()
            .is_some_and(|source_db| !source_db.may_contain_module(module))
            && self.config.sub_configs.is_empty()
            && !self.config.fallback_search_path.depends_on_importing_file()
    }

    #[allow(unused)] // will be used soon
    fn find_import_with_phantom_paths(
        &self,
        module: ModuleName,
        origin: Option<&ModulePath>,
        timing: Option<&TransactionTimingCounters>,
    ) -> (FindingOrError<ModulePath>, Arc<Vec<PathBuf>>) {
        let cached = self
            .cache
            .ensure(&(module.dupe(), origin.cloned()), || {
                let phantom_paths = Vec::new();
                let result = find_import(
                    &self.config,
                    module,
                    FindImportOptions {
                        origin,
                        timing,
                        ..FindImportOptions::new(&self.dir_cache)
                    },
                );
                (result, Arc::new(phantom_paths))
            })
            .0;
        (cached.0.dupe(), cached.1.dupe())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::path::PathBuf;

    use pyrefly_build::handle::Handle;
    use pyrefly_build::source_db::LiveSourceDatabase;
    use pyrefly_build::source_db::SourceDatabase;
    use pyrefly_build::source_db::map_db::MapDatabase;
    use pyrefly_util::test_path::TestPath;

    use super::*;
    use crate::module::bundled::BundledStub;
    use crate::module::typeshed::typeshed;

    /// Resolves `module` to `path`, but only for imports from `owner`.
    #[derive(Debug)]
    struct OwnerOnlyDatabase {
        owner: ModulePath,
        module: ModuleName,
        path: ModulePath,
    }

    impl SourceDatabase for OwnerOnlyDatabase {
        fn lookup(
            &self,
            module: ModuleName,
            origin: Option<&Path>,
            _: Option<ModuleStyle>,
        ) -> Option<ModulePath> {
            (module == self.module && origin == Some(self.owner.as_path()))
                .then(|| self.path.dupe())
        }

        fn handle_from_module_path(&self, _: &ModulePath) -> Option<Handle> {
            None
        }

        fn as_live_source_database(&self) -> Option<&dyn LiveSourceDatabase> {
            None
        }
    }

    #[test]
    fn test_bundled_result_lookup_order() {
        let owner = ModulePath::memory(PathBuf::from("owner/main.py"));
        let other = ModulePath::memory(PathBuf::from("other/main.py"));
        let owned = ModulePath::memory(PathBuf::from("owner/typing_extensions.py"));
        let module = ModuleName::typing_extensions();
        let new_loader = || {
            let mut config = ConfigFile::default();
            config.python_environment.set_empty_to_default();
            config.source_db = Some(ArcId::new(Box::new(OwnerOnlyDatabase {
                owner: owner.dupe(),
                module,
                path: owned.dupe(),
            })));
            config.configure();
            LoaderFindCache::new(ArcId::new(config), Arc::default())
        };
        let find = |loader: &LoaderFindCache, origin: &ModulePath| {
            loader
                .find_import(module, Some(origin), None)
                .finding()
                .unwrap()
        };
        let bundled = typeshed().unwrap().find(module).unwrap();

        let owner_first = new_loader();
        assert_eq!(find(&owner_first, &owner), owned);
        assert_eq!(find(&owner_first, &other), bundled);
        // The loader shares the bundled result that `other` found with every origin, so the
        // owner's result depends on lookup order.
        assert_eq!(find(&owner_first, &owner), bundled);

        let other_first = new_loader();
        assert_eq!(find(&other_first, &other), bundled);
        assert_eq!(find(&other_first, &owner), bundled);
    }

    #[test]
    fn test_use_shape_comments_and_stubs_bundled_cache() {
        let tempdir = tempfile::tempdir().unwrap();
        let root = tempdir.path();
        TestPath::setup_test_directory(
            root,
            vec![
                TestPath::dir("six", vec![TestPath::file("__init__.py")]),
                TestPath::dir("six-shape-stubs", vec![TestPath::file("__init__.pyi")]),
            ],
        );
        let first = ModulePath::memory(root.join("first/main.py"));
        let second = ModulePath::memory(root.join("second/main.py"));
        for compatibility in [false, true] {
            let mut config = ConfigFile::parse_config(&format!(
                "use-shape-comments-and-stubs = {compatibility}\n\
                 [[sub-config]]\n\
                 matches = '**/second/**'\n",
            ))
            .unwrap();
            config.python_environment.set_empty_to_default();
            config.python_environment.site_package_path = Some(vec![root.to_path_buf()]);
            config.disable_search_path_heuristics = true;
            config.configure();
            let config = ArcId::new(config);
            for origins in [[&first, &second, &first], [&second, &first, &second]] {
                let loader = LoaderFindCache::new(config.dupe(), Arc::default());
                for origin in origins {
                    let path = loader
                        .find_import(ModuleName::from_str("six"), Some(origin), None)
                        .finding()
                        .unwrap();
                    if compatibility {
                        assert_eq!(
                            path,
                            ModulePath::filesystem(root.join("six-shape-stubs/__init__.pyi"))
                        );
                    } else {
                        assert!(path.is_bundled(), "opt-out must restore the bundled stub");
                    }
                }
            }
        }
    }

    #[test]
    fn test_tensor_shapes_missing_marker_uses_origin_independent_cache_entry() {
        let mut config = ConfigFile::default();
        config.python_environment.set_empty_to_default();
        let sys_info = config.get_sys_info();
        let mut sourcedb = MapDatabase::new(sys_info);
        sourcedb.insert(
            ModuleName::from_str("a"),
            ModulePath::memory(PathBuf::from("a.py")),
        );
        sourcedb.insert(
            ModuleName::from_str("b"),
            ModulePath::memory(PathBuf::from("b.py")),
        );
        config.source_db = Some(ArcId::new(Box::new(sourcedb)));
        config.configure();

        let loader = LoaderFindCache::new(ArcId::new(config), Arc::default());
        let origin_a = ModulePath::memory(PathBuf::from("a.py"));
        let origin_b = ModulePath::memory(PathBuf::from("b.py"));

        assert!(
            loader
                .find_import_for_tensor_shapes(Some(&origin_a), None)
                .finding()
                .is_none()
        );
        assert!(
            loader
                .find_import_for_tensor_shapes(Some(&origin_b), None)
                .finding()
                .is_none()
        );

        let shape_extensions = ModuleName::from_str("shape_extensions");
        let keys = loader
            .cache
            .keys()
            .filter(|(module, _)| *module == shape_extensions)
            .map(|(_, origin)| origin.dupe())
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            vec![None],
            "missing shape_extensions should be cached once under the origin-independent key"
        );
    }

    #[test]
    fn test_source_lookup_bypasses_only_configured_replacement() {
        let tempdir = tempfile::tempdir().unwrap();
        let root = tempdir.path();
        TestPath::setup_test_directory(
            root,
            vec![TestPath::file("replaced.py"), TestPath::file("regular.py")],
        );
        let mut config = ConfigFile::parse_config("replace-imports-with-any = [\"replaced\"]")
            .expect("test configuration should parse");
        config.source = ConfigSource::File(root.join("pyrefly.toml"));
        config.interpreters.skip_interpreter_query = true;
        config.search_path_from_file = vec![root.to_path_buf()];
        config.configure();

        let loader = LoaderFindCache::new(ArcId::new(config), Arc::default());
        let fallback_style = Some(ModuleStyle::Interface);
        let find_source = |module| {
            loader.find_import_including_replaced(
                module,
                None,
                ModuleStyle::Executable,
                fallback_style,
                false,
                None,
            )
        };
        let regular = ModuleName::from_str("regular");
        assert_eq!(
            find_source(regular),
            FindingOrError::new_finding(ModulePath::filesystem(root.join("regular.py")))
        );
        assert!(
            loader
                .replaced_source_cache
                .get(&(
                    regular,
                    None,
                    ModuleStyle::Executable,
                    fallback_style,
                    false
                ))
                .is_none(),
            "ordinary imports should not enter the replaced-source cache"
        );

        let replaced = ModuleName::from_str("replaced");
        assert_eq!(
            loader.find_import_including_replaced(
                replaced,
                None,
                ModuleStyle::Interface,
                None,
                false,
                None,
            ),
            FindingOrError::Error(FindError::Ignored),
            "disabled style fallback should preserve the ignored result"
        );
        assert_eq!(
            find_source(replaced),
            FindingOrError::new_finding(ModulePath::filesystem(root.join("replaced.py")))
        );
        assert!(
            loader
                .replaced_source_cache
                .get(&(
                    replaced,
                    None,
                    ModuleStyle::Executable,
                    fallback_style,
                    false
                ))
                .is_some(),
            "configured replacements should cache their source lookup"
        );
    }
}
