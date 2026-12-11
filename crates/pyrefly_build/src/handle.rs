/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cmp::Ordering;
use std::hash::Hash;
use std::hash::Hasher;
use std::path::PathBuf;

use dupe::Dupe;
use pyrefly_python::module_key::ExactModuleKey;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_name::ModuleNameWithKind;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::sys_info::SysInfo;
use static_interner::Intern;
use static_interner::Interner;

static SITE_PACKAGE_PATH_INTERNER: Interner<Vec<PathBuf>> = Interner::new();

/// The site-package path of a Python environment. Interned so that copying, comparing and
/// hashing it is cheap. There is about one value per Python environment, so the memory that
/// interning never frees is negligible.
#[derive(Clone, Dupe, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SitePackagePath(Intern<Vec<PathBuf>>);

impl SitePackagePath {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self(SITE_PACKAGE_PATH_INTERNER.intern(paths))
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.0
    }

    /// Every site-package path interned so far.
    pub fn all() -> impl Iterator<Item = Self> {
        SITE_PACKAGE_PATH_INTERNER.iter().map(Self)
    }
}

/// A handle to a Python module, containing its key, system information and the Python environment
/// it is checked in.
#[derive(Debug, Clone, Dupe)]
pub struct Handle {
    /// The module's name and the path it was loaded from. A handle identifies its module by the
    /// exact key, so the in-memory and on-disk versions of a file have different handles.
    key: ModuleKey,
    /// Whether the module name was inferred by fallback search path heuristics. This is not part of
    /// the handle's identity: equality, hashing and ordering ignore it.
    is_fallback: bool,
    sys_info: SysInfo,
    /// The site-package path of the Python environment this module is checked in, when that is an
    /// importer's environment rather than its own config's. One file can therefore have several
    /// handles.
    importer_site_package_path: Option<SitePackagePath>,
    /// Whether import resolution for this handle and its transitive imports ignores
    /// `replace-imports-with-any` and `replace-untyped-imports-with-any`. Used on demand by IDE
    /// queries while keeping the type-checking view untouched.
    ignore_import_replacements: bool,
}

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

impl Eq for Handle {}

impl Hash for Handle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.identity().hash(state);
    }
}

impl PartialOrd for Handle {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Handle {
    fn cmp(&self, other: &Self) -> Ordering {
        self.identity().cmp(&other.identity())
    }
}

impl Handle {
    /// Create a new handle with a guaranteed module name.
    pub fn new(module: ModuleName, path: ModulePath, sys_info: SysInfo) -> Self {
        Self::from_key(ModuleKey::new(module, &path), sys_info)
    }

    /// Create a new handle with a guaranteed module name for the module with `key`.
    pub fn from_key(key: ModuleKey, sys_info: SysInfo) -> Self {
        Self {
            key,
            is_fallback: false,
            sys_info,
            importer_site_package_path: None,
            ignore_import_replacements: false,
        }
    }

    /// A handle for another module with the same `SysInfo`, checked in the Python environment of
    /// its own config.
    pub fn for_module(&self, module: ModuleName, path: ModulePath) -> Self {
        Self::new(module, path, self.sys_info.dupe())
    }

    /// Create a new handle from a ModuleNameWithKind.
    pub fn from_with_module_name_kind(
        module: ModuleNameWithKind,
        path: ModulePath,
        sys_info: SysInfo,
    ) -> Self {
        Self {
            is_fallback: module.is_fallback(),
            ..Self::new(module.name(), path, sys_info)
        }
    }

    /// The fields that equality, hashing and ordering compare.
    fn identity(&self) -> (ExactModuleKey, SysInfo, Option<SitePackagePath>, bool) {
        (
            self.key.exact(),
            self.sys_info,
            self.importer_site_package_path,
            self.ignore_import_replacements,
        )
    }

    /// This module, checked in the Python environment with site-package path `path`, or in the
    /// Python environment of its own config if `path` is `None`.
    pub fn with_importer_site_package_path(self, path: Option<SitePackagePath>) -> Self {
        Self {
            importer_site_package_path: path,
            ..self
        }
    }

    /// This module, with import-replacement bypassing enabled or disabled.
    #[expect(dead_code, reason = "preparatory plumbing for an upcoming commit")]
    pub(crate) fn with_ignore_import_replacements(self, ignore: bool) -> Self {
        Self {
            ignore_import_replacements: ignore,
            ..self
        }
    }

    /// Get the underlying module name.
    pub fn module(&self) -> ModuleName {
        self.key.name()
    }

    /// Get the module name kind (guaranteed or fallback).
    pub fn module_kind(&self) -> ModuleNameWithKind {
        if self.is_fallback {
            ModuleNameWithKind::fallback(self.module())
        } else {
            ModuleNameWithKind::guaranteed(self.module())
        }
    }

    pub fn path(&self) -> &ModulePath {
        self.key.path()
    }

    /// The module's name and the path it was loaded from.
    pub fn key(&self) -> ModuleKey {
        self.key
    }

    pub fn sys_info(&self) -> &SysInfo {
        &self.sys_info
    }

    pub fn importer_site_package_path(&self) -> Option<SitePackagePath> {
        self.importer_site_package_path
    }

    #[expect(dead_code, reason = "preparatory plumbing for an upcoming commit")]
    pub(crate) fn ignore_import_replacements(&self) -> bool {
        self.ignore_import_replacements
    }

    /// Returns true if this handle's module name was created using fallback heuristics.
    /// When true, the module name is not reliable for determining project structure.
    pub fn is_fallback(&self) -> bool {
        self.is_fallback
    }
}
