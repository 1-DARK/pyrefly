/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cmp::Ordering;
use std::fmt;
use std::fmt::Debug;
use std::hash::Hash;
use std::hash::Hasher;

use dupe::Dupe;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;
use static_interner::Intern;
use static_interner::Interner;

use crate::module_name::ModuleName;
use crate::module_path::ModulePath;

/// Holds one entry for each distinct module name and path that a key was created for. Entries are
/// never freed, so it grows with the number of distinct modules seen, not with edits.
static MODULE_KEY_INTERNER: Interner<ModuleIdentity> = Interner::new();

/// The interner deduplicates by exact name and paths, so a file open in memory and the same file on
/// disk are separate entries.
#[derive(PartialEq, Eq)]
struct ModuleIdentity {
    name: ModuleName,
    path: ModulePath,
    /// If this module is loaded as the module beneath a partial shape-stub file, that file.
    overlay: Option<ModulePath>,
}

impl ModuleIdentity {
    /// The fields that `ModuleKey` compares, in the order it compares them.
    fn key_eq(&self) -> (ModuleName, ModulePath, Option<ModulePath>) {
        (
            self.name,
            self.path.to_key_eq(),
            self.overlay.as_ref().map(ModulePath::to_key_eq),
        )
    }
}

/// Hashes only what `ModuleKey` compares, so that keys that compare equal have the same hash.
impl Hash for ModuleIdentity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_eq().hash(state);
    }
}

/// Identifies a module by its name and the path it was loaded from, so that it tells apart two
/// files with the same module name, such as a stub on the search path and the typeshed module it
/// shadows, and the two module names of one file. The module beneath a partial shape-stub file also
/// records that file, since its bindings refer to the file and differ from those of the same file
/// loaded normally. It is interned, so it is one word, `Copy`, and usually compared by pointer.
///
/// Two keys are equal when their names are equal and their paths are equal after
/// `ModulePath::to_key_eq`, as for `Class`: a file open in memory and the same file on disk are
/// the same module. Keys are ordered by name and then by path, which is the same in every run.
///
/// Code that looks a module up, or caches data by module, must use `exact` instead: the in-memory
/// and on-disk versions of a file are loaded and solved separately, and can hold different
/// contents. `path` returns the path that the key was created with, which is the one to look the
/// module up by.
#[derive(Clone, Copy, Dupe)]
pub struct ModuleKey(Intern<ModuleIdentity>);

/// Identifies a module by the exact name and path it was loaded from, for maps that look modules
/// up or cache their data. Unlike `ModuleKey`, the in-memory and on-disk versions of a file are
/// different keys. Equality compares interned pointers.
#[derive(Clone, Copy, Dupe, PartialEq, Eq, Hash)]
pub struct ExactModuleKey(Intern<ModuleIdentity>);

impl ModuleKey {
    pub fn new(name: ModuleName, path: &ModulePath) -> Self {
        Self(MODULE_KEY_INTERNER.intern(ModuleIdentity {
            name,
            path: path.dupe(),
            overlay: None,
        }))
    }

    /// The key of module `name` loaded from `path` as the module beneath the partial shape-stub
    /// file at `overlay`.
    pub fn upstream(name: ModuleName, path: &ModulePath, overlay: &ModulePath) -> Self {
        Self(MODULE_KEY_INTERNER.intern(ModuleIdentity {
            name,
            path: path.dupe(),
            overlay: Some(overlay.dupe()),
        }))
    }

    pub fn name(self) -> ModuleName {
        self.0.deref_static().name
    }

    pub fn path(self) -> &'static ModulePath {
        &self.0.deref_static().path
    }

    /// If this module is loaded as the module beneath a partial shape-stub file, that file.
    pub fn overlay(self) -> Option<&'static ModulePath> {
        self.0.deref_static().overlay.as_ref()
    }

    pub fn exact(self) -> ExactModuleKey {
        ExactModuleKey(self.0)
    }
}

/// The interned hash, which covers only what `eq` compares (see `ModuleIdentity`).
impl Hash for ModuleKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl PartialEq for ModuleKey {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || self.0.key_eq() == other.0.key_eq()
    }
}

impl Eq for ModuleKey {}

impl PartialOrd for ModuleKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ModuleKey {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.0 == other.0 {
            return Ordering::Equal;
        }
        self.0.key_eq().cmp(&other.0.key_eq())
    }
}

impl<To: 'static> Visit<To> for ModuleKey {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a To)) {}
}

impl<To: 'static> VisitMut<To> for ModuleKey {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut To)) {}
}

impl PartialOrd for ExactModuleKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Orders by name and then by exact paths, which is the same in every run. Unlike `ModuleKey`, the
/// in-memory and on-disk versions of a file are ordered apart.
impl Ord for ExactModuleKey {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.0 == other.0 {
            return Ordering::Equal;
        }
        let (this, other) = (self.0.deref_static(), other.0.deref_static());
        (this.name, &this.path, &this.overlay).cmp(&(other.name, &other.path, &other.overlay))
    }
}

impl Debug for ModuleKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_tuple("ModuleKey");
        f.field(&self.name().as_str()).field(self.path());
        if let Some(overlay) = self.overlay() {
            f.field(overlay);
        }
        f.finish()
    }
}

impl Debug for ExactModuleKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ExactModuleKey")
            .field(&ModuleKey(self.0))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn test_module_key_identity() {
        let name = ModuleName::from_str("foo");
        let disk = ModuleKey::new(name, &ModulePath::filesystem(PathBuf::from("a/foo.py")));
        let memory = ModuleKey::new(name, &ModulePath::memory(PathBuf::from("a/foo.py")));
        let other = ModuleKey::new(name, &ModulePath::filesystem(PathBuf::from("b/foo.py")));
        assert_eq!(
            disk,
            ModuleKey::new(name, &ModulePath::filesystem(PathBuf::from("a/foo.py")))
        );
        assert_eq!(disk, memory);
        assert_eq!(disk.cmp(&memory), Ordering::Equal);
        assert_eq!(
            memory.path(),
            &ModulePath::memory(PathBuf::from("a/foo.py"))
        );
        assert_ne!(disk, other);
        assert_eq!(disk.cmp(&other), Ordering::Less);
        let bar = ModuleKey::new(
            ModuleName::from_str("bar"),
            &ModulePath::filesystem(PathBuf::from("z/bar.py")),
        );
        assert_eq!(bar.cmp(&disk), Ordering::Less);
    }

    #[test]
    fn test_exact_module_key_keeps_memory_and_disk_apart() {
        let name = ModuleName::from_str("foo");
        let disk = ModuleKey::new(name, &ModulePath::filesystem(PathBuf::from("a/foo.py")));
        let memory = ModuleKey::new(name, &ModulePath::memory(PathBuf::from("a/foo.py")));
        // The same module, but two modules to look up.
        assert_eq!(disk, memory);
        assert_ne!(disk.exact(), memory.exact());
        assert_ne!(disk.exact().cmp(&memory.exact()), Ordering::Equal);
        assert_eq!(
            disk.exact(),
            ModuleKey::new(name, &ModulePath::filesystem(PathBuf::from("a/foo.py"))).exact()
        );
    }

    #[test]
    fn test_upstream_module_key() {
        // The module beneath a partial file is a different module from the same file loaded
        // normally, and from the same file beneath another partial file.
        let name = ModuleName::from_str("foo");
        let path = ModulePath::filesystem(PathBuf::from("site/foo/__init__.py"));
        let overlay = ModulePath::filesystem(PathBuf::from("site/foo-shape-stubs/__init__.pyi"));
        let other_overlay =
            ModulePath::filesystem(PathBuf::from("lib/foo-shape-stubs/__init__.pyi"));
        let upstream = ModuleKey::upstream(name, &path, &overlay);
        let normal = ModuleKey::new(name, &path);
        assert_eq!(upstream.name(), name);
        assert_eq!(upstream.path(), &path);
        assert_eq!(upstream.overlay(), Some(&overlay));
        assert_eq!(normal.overlay(), None);
        assert_ne!(upstream, normal);
        assert_ne!(upstream.exact(), normal.exact());
        assert_ne!(upstream, ModuleKey::upstream(name, &path, &other_overlay));
        // As for other keys, the in-memory and on-disk versions of the files are the same module.
        let memory_overlay = ModulePath::memory(PathBuf::from("site/foo-shape-stubs/__init__.pyi"));
        assert_eq!(upstream, ModuleKey::upstream(name, &path, &memory_overlay));
    }

    #[test]
    fn test_module_key_one_file_two_names() {
        // One file imported under two module names is two modules.
        let path = ModulePath::filesystem(PathBuf::from("src/foo/shared.py"));
        let short = ModuleKey::new(ModuleName::from_str("foo.shared"), &path);
        let long = ModuleKey::new(ModuleName::from_str("src.foo.shared"), &path);
        assert_ne!(short, long);
        assert_ne!(short.exact(), long.exact());
        assert_eq!(short.path(), long.path());
    }
}
