/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ffi::OsString;
use std::fmt;
use std::iter;
use std::mem;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use dupe::Dupe;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_name::ModuleNameWithKind;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::module_path::ModulePathDetails;
use pyrefly_util::absolutize::Absolutize as _;
use pyrefly_util::arc_id::ArcId;
use pyrefly_util::lined_buffer::DisplayRange;
use pyrefly_util::lock::Mutex;
use pyrefly_util::upward_search::FileGroup;
use pyrefly_util::upward_search::UpwardSearch;
use tracing::Level;
use tracing::debug;
use tracing::enabled;
use tracing::error;
use tracing::info;
use tracing::warn;

use crate::config::ConfigFile;
use crate::config::ConfigSource;
use crate::error_kind::Severity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigErrorLocation {
    pub path: PathBuf,
    pub range: Option<DisplayRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    severity: Severity,
    msg: String,
    diagnostic_message: Option<String>,
    location: Option<ConfigErrorLocation>,
    /// Whether the error reports that the running Pyrefly is not the version that the project
    /// requires, which the CLI check reports with its own exit code.
    is_version_mismatch: bool,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.location {
            Some(location) => write!(f, "{}: {}", location.path.display(), self.msg),
            None => f.write_str(&self.msg),
        }
    }
}

impl ConfigError {
    pub fn error(msg: anyhow::Error) -> Self {
        Self::error_message(format!("{msg:#}"))
    }

    fn error_message(msg: String) -> Self {
        Self {
            severity: Severity::Error,
            msg,
            diagnostic_message: None,
            location: None,
            is_version_mismatch: false,
        }
    }

    pub fn warn(msg: anyhow::Error) -> Self {
        Self {
            severity: Severity::Warn,
            msg: format!("{msg:#}"),
            diagnostic_message: None,
            location: None,
            is_version_mismatch: false,
        }
    }

    pub(crate) fn version_mismatch(msg: anyhow::Error) -> Self {
        Self {
            severity: Severity::Error,
            msg: format!("{msg:#}"),
            diagnostic_message: None,
            location: None,
            is_version_mismatch: true,
        }
    }

    pub(crate) fn with_diagnostic_message(mut self, message: String) -> Self {
        self.diagnostic_message = Some(message);
        self
    }

    pub(crate) fn with_location(mut self, path: PathBuf, range: Option<DisplayRange>) -> Self {
        self.location = Some(ConfigErrorLocation { path, range });
        self
    }

    pub(crate) fn with_default_path(mut self, path: &Path) -> Self {
        if self.location.is_none() {
            self.location = Some(ConfigErrorLocation {
                path: path.to_path_buf(),
                range: None,
            });
        }
        self
    }

    pub fn print(&self) {
        match self.severity {
            Severity::Error => {
                error!("{self}");
            }
            Severity::Warn => {
                warn!("{self}");
            }
            Severity::Hint | Severity::Info => {
                info!("{self}");
            }
            Severity::Ignore => {}
        }
    }

    pub(crate) fn context(mut self, context: String) -> Self {
        self.msg = format!("{context}: {}", self.msg);
        if let Some(message) = &mut self.diagnostic_message {
            *message = format!("{context}: {message}");
        }
        self
    }

    pub fn severity(&self) -> Severity {
        self.severity
    }

    pub fn location(&self) -> Option<&ConfigErrorLocation> {
        self.location.as_ref()
    }

    pub fn is_version_mismatch(&self) -> bool {
        self.is_version_mismatch
    }

    pub fn get_message(&self) -> String {
        self.diagnostic_message
            .as_ref()
            .unwrap_or(&self.msg)
            .clone()
    }
}

fn push_unique_errors(accumulated: &mut Vec<ConfigError>, errors: Vec<ConfigError>) {
    for error in errors {
        if !accumulated.contains(&error) {
            accumulated.push(error);
        }
    }
}

/// When debugging is enabled, log errors.
pub fn debug_log(errors: Vec<ConfigError>) {
    if enabled!(Level::DEBUG) {
        for e in errors {
            debug!("{e}");
        }
    }
}

/// Function to run before checking cached state.
type BeforeCallback =
    Box<dyn Fn(ModuleName, &ModulePath) -> anyhow::Result<Option<ArcId<ConfigFile>>> + Send + Sync>;

/// Function to load a config file from disk.
type LoadCallback = Box<dyn Fn(&Path) -> (ArcId<ConfigFile>, Vec<ConfigError>) + Send + Sync>;

/// Fallback function when no config file exists or loading fails.
///
/// Returns the config along with any user-facing warnings produced while configuring it,
/// such as an interpreter-discovery failure. Callers accumulate these like config-file errors.
type FallbackCallback = Box<
    dyn Fn(ModuleNameWithKind, &ModulePath) -> (ArcId<ConfigFile>, Vec<ConfigError>) + Send + Sync,
>;

/// Function that gives the config of a path.
pub type LookupCallback = Arc<dyn Fn(&Path) -> ArcId<ConfigFile> + Send + Sync>;

/// Function that replaces the config found for a Python file with one for that file alone, such
/// as a PEP 723 script that runs in its own environment.
type FileCallback = Box<dyn Fn(ArcId<ConfigFile>, &ModulePath) -> ArcId<ConfigFile> + Send + Sync>;

/// A way to find a config file given a directory or Python file.
/// Uses a lot of caching.
pub struct ConfigFinder {
    /// The cached state, with previously found entries.
    search: UpwardSearch<ArcId<ConfigFile>>,
    /// The errors that have occurred when loading.
    errors: Arc<Mutex<Vec<ConfigError>>>,
    /// If this returns a value, it is _not_ cached.
    /// If this returns anything other than `Ok`, the rest of the functions are used.
    before: BeforeCallback,
    /// If there is no config file, or loading it fails, use this fallback.
    fallback: FallbackCallback,
    /// Applied to every config that [`Self::python_file`] returns.
    file: FileCallback,
    clear_extra_caches: Box<dyn Fn() + Send + Sync>,
}

impl ConfigFinder {
    /// Create a new ConfigFinder a way to load a config file, and a default if that errors or there is no file.
    pub fn new(
        load: LoadCallback,
        fallback: FallbackCallback,
        clear_extra_caches: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self::new_custom(
            Box::new(|_, _| Ok(None)),
            load,
            fallback,
            Box::new(|config, _| config),
            clear_extra_caches,
        )
    }

    /// Create a new ConfigFinder that always returns the same constant.
    pub fn new_constant(constant: ArcId<ConfigFile>) -> Self {
        Self::new_lookup(
            Arc::new(move |_| constant.dupe()),
            Box::new(|config, _| config),
        )
    }

    /// Create a new ConfigFinder that returns `lookup(path)` for each path, without an upward
    /// search, passed through `file` for each Python file.
    pub fn new_lookup(lookup: LookupCallback, file: FileCallback) -> Self {
        let lookup2 = lookup.dupe();
        let lookup3 = lookup.dupe();
        Self::new_custom(
            Box::new(move |_, path| Ok(Some(lookup(path.as_path())))),
            Box::new(move |config_file| (lookup2(config_file), Vec::new())),
            Box::new(move |_, path| (lookup3(path.as_path()), Vec::new())),
            file,
            Box::new(|| {}),
        )
    }

    /// Create a new ConfigFinder, but with a custom way to produce a result from a Python file.
    /// If the `before` function fails to produce a config, then the other methods will be used.
    /// The `before` function is not cached in any way.
    pub fn new_custom(
        before: BeforeCallback,
        load: LoadCallback,
        fallback: FallbackCallback,
        file: FileCallback,
        clear_extra_caches: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        let errors = Arc::new(Mutex::new(Vec::new()));
        let errors2 = errors.dupe();

        Self {
            search: UpwardSearch::new_grouped(
                vec![
                    // Group 1: Prefer config files with actual Pyrefly configuration.
                    // For `pyproject.toml`, this requires a `[tool.pyrefly]` section
                    // (even if empty). A real pyrefly config always takes highest
                    // priority, even over Python tool markers in closer directories.
                    FileGroup::new(
                        ConfigFile::CONFIG_FILE_NAMES
                            .iter()
                            .map(OsString::from)
                            .collect(),
                        |c: &ArcId<ConfigFile>| {
                            matches!(
                                c.source,
                                ConfigSource::File(_) | ConfigSource::FailedParse(_)
                            )
                        },
                    ),
                    // Group 2: pyproject.toml files with Python tool sections
                    // (e.g. [tool.ruff], [tool.mypy], [tool.pyright]) are a strong
                    // signal of a Python project root. They take priority over bare
                    // markers but never supersede real pyrefly configuration.
                    FileGroup::new(
                        iter::once(&ConfigFile::PYPROJECT_FILE_NAME)
                            .map(OsString::from)
                            .collect(),
                        |c: &ArcId<ConfigFile>| {
                            matches!(c.source, ConfigSource::PythonToolMarker(_))
                        },
                    ),
                    // Group 3: Fallback search, taking any marker files that we can
                    // find. For `pyproject.toml`, no `[tool.pyrefly]` is required
                    // (though previous search groups would have ruled that out already).
                    FileGroup::new_simple(
                        iter::once(&ConfigFile::PYPROJECT_FILE_NAME)
                            .chain(ConfigFile::ADDITIONAL_ROOT_FILE_NAMES)
                            .map(OsString::from)
                            .collect(),
                    ),
                ],
                move |x| {
                    let (v, errors) = load(x);
                    push_unique_errors(&mut errors2.lock(), errors);
                    v
                },
            ),
            errors,
            before,
            fallback,
            file,
            clear_extra_caches,
        }
    }

    /// Invalidate all data stored in the config.
    pub fn clear(&self) {
        self.search.clear();
        (self.clear_extra_caches)();
        *self.errors.lock() = Vec::new();
    }

    /// Collect all the current errors that have been produced, and clear them.
    pub fn errors(&self) -> Vec<ConfigError> {
        mem::take(&mut self.errors.lock())
    }

    /// Return a snapshot of all currently retained errors without clearing them.
    pub fn clone_errors(&self) -> Vec<ConfigError> {
        self.errors.lock().clone()
    }

    pub fn add_errors(&self, errors: Vec<ConfigError>) {
        push_unique_errors(&mut self.errors.lock(), errors);
    }

    /// Print and clear all accumulated config errors.
    pub fn print_errors(&self) {
        for error in self.errors() {
            error.print();
        }
    }

    /// Get the config file associated with a directory. If no config exists on disk,
    /// returns `None`.
    pub fn directory(&self, dir: &Path) -> Option<ArcId<ConfigFile>> {
        self.search.directory(dir)
    }

    /// Get the config file given a Python file. If no config exists on disk, one will be
    /// constructed.
    pub fn python_file(&self, name: ModuleNameWithKind, path: &ModulePath) -> ArcId<ConfigFile> {
        let module_name = name.name();
        match (self.before)(module_name, path) {
            Ok(Some(x)) => return (self.file)(x, path),
            Ok(None) => {}
            Err(e) => {
                push_unique_errors(&mut self.errors.lock(), vec![ConfigError::error(e)]);
            }
        }

        let f = |dir: Option<&Path>| -> (ArcId<ConfigFile>, Vec<ConfigError>) {
            match dir {
                Some(parent) => match self.search.directory_absolute(parent) {
                    Some(config) => (config, Vec::new()),
                    None => (self.fallback)(name, path),
                },
                None => (self.fallback)(name, path),
            }
        };

        let (config, errors) = match path.details() {
            ModulePathDetails::FileSystem(x) | ModulePathDetails::Memory(x) => {
                let absolute = x.absolutize();
                f(absolute.parent())
            }
            ModulePathDetails::Namespace(x) => f(Some(&x.absolutize())),
            ModulePathDetails::BundledTypeshed(_) => f(None),
            ModulePathDetails::BundledTypeshedThirdParty(_) => f(None),
            ModulePathDetails::BundledThirdParty(_) => f(None),
        };
        // One run can synthesize configs for several module paths, and the same user-facing
        // warning may be produced for more than one of them; report it once.
        push_unique_errors(&mut self.errors.lock(), errors);
        (self.file)(config, path)
    }

    /// If we have an error, print all the errors that the config finder has accumulated. This is used
    /// to ensure that config errors are still surfaced if we exit early.
    pub fn checkpoint<R, E>(&self, result: Result<R, E>) -> Result<R, E> {
        if result.is_err() {
            self.print_errors();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::finder::*;

    #[test]
    fn test_clone_errors_deduplicates_without_draining() {
        let root = TempDir::new().unwrap();
        let (dir_a, dir_b) = (root.path().join("a"), root.path().join("b"));
        for dir in [&dir_a, &dir_b] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(ConfigFile::PYREFLY_FILE_NAME), "").unwrap();
        }
        let shared_error = ConfigError::error_message("broken".to_owned())
            .with_location(root.path().join("workspace.toml"), None);
        let err = shared_error.clone();
        let finder = ConfigFinder::new(
            Box::new(move |p| {
                let config = ConfigFile {
                    source: ConfigSource::FailedParse(p.to_path_buf()),
                    ..Default::default()
                };
                (ArcId::new(config), vec![err.clone()])
            }),
            Box::new(|_, _| (ArcId::new(ConfigFile::default()), Vec::new())),
            Box::new(|| {}),
        );
        let _ = finder.directory(&dir_a);
        let _ = finder.directory(&dir_b);
        assert_eq!(finder.clone_errors(), vec![shared_error.clone()]);
        assert_eq!(finder.errors(), vec![shared_error]);
        assert!(finder.clone_errors().is_empty());
    }
}
