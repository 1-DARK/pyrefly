/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::ops::DerefMut;
use std::path::Path;

use dupe::Dupe as _;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::module_path::ModuleStyle;
use pyrefly_python::sys_info::SysInfo;
use starlark_map::small_map::SmallMap;
use vec1::Vec1;

use crate::handle::Handle;
use crate::source_db::LiveSourceDatabase;
use crate::source_db::ModuleEnumerator;
use crate::source_db::SourceDatabase;

/// A simple [`SourceDatabase`] that can be used for easy setup and testing.
#[derive(Debug, PartialEq, Eq)]
pub struct MapDatabase(SmallMap<ModuleName, Vec1<ModulePath>>, SysInfo);

impl MapDatabase {
    pub fn new(sys_info: SysInfo) -> Self {
        Self(SmallMap::new(), sys_info)
    }

    pub fn insert(&mut self, name: ModuleName, path: ModulePath) {
        match self.0.get_mut(&name) {
            Some(list) => list.push(path),
            None => {
                self.0.insert(name, Vec1::new(path));
            }
        }
    }
}

impl Deref for MapDatabase {
    type Target = SmallMap<ModuleName, Vec1<ModulePath>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for MapDatabase {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl MapDatabase {
    /// The first of `paths` with the given style, or else the last of them.
    fn select<'a>(
        mut paths: impl DoubleEndedIterator<Item = &'a ModulePath> + Clone,
        style: Option<ModuleStyle>,
    ) -> Option<ModulePath> {
        let style = style.unwrap_or(ModuleStyle::Interface);
        paths
            .clone()
            .find(|p| p.style() == style)
            .or_else(|| paths.next_back())
            .map(|p| p.dupe())
    }
}

impl SourceDatabase for MapDatabase {
    fn may_contain_module(&self, module: ModuleName) -> bool {
        self.0.contains_key(&module)
    }

    fn lookup(
        &self,
        module: ModuleName,
        _: Option<&Path>,
        style: Option<ModuleStyle>,
    ) -> Option<ModulePath> {
        Self::select(self.0.get(&module)?.iter(), style)
    }

    fn lookup_upstream(
        &self,
        module: ModuleName,
        _: Option<&Path>,
        style: Option<ModuleStyle>,
    ) -> Option<ModulePath> {
        let paths = self.0.get(&module)?.iter();
        Self::select(paths.filter(|p| !p.is_shape_stub(module)), style)
    }

    fn handle_from_module_path(&self, module_path: &ModulePath) -> Option<Handle> {
        let (name, _) = self
            .0
            .iter()
            .find(|(_, paths)| paths.iter().any(|p| p == module_path))?;
        Some(Handle::new(name.dupe(), module_path.dupe(), self.1.dupe()))
    }

    fn as_live_source_database(&self) -> Option<&dyn LiveSourceDatabase> {
        None
    }
}

impl ModuleEnumerator for MapDatabase {
    fn modules_to_check(&self) -> Vec<Handle> {
        self.0
            .iter()
            .flat_map(|(name, paths)| paths.iter().map(move |p| (name, p)))
            .map(|(name, path)| Handle::new(name.dupe(), path.dupe(), self.1.dupe()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_may_contain_module() {
        let mut db = MapDatabase::new(SysInfo::default());
        db.insert(
            ModuleName::from_str("present"),
            ModulePath::filesystem(Path::new("/present.py").to_path_buf()),
        );

        assert!(db.may_contain_module(ModuleName::from_str("present")));
        assert!(!db.may_contain_module(ModuleName::from_str("missing")));
    }

    #[test]
    fn test_lookup_upstream_skips_shape_stubs() {
        let foo = ModuleName::from_str("foo");
        let shape_stub =
            ModulePath::filesystem(Path::new("/foo-shape-stubs/__init__.pyi").to_path_buf());
        let runtime = ModulePath::filesystem(Path::new("/foo/__init__.py").to_path_buf());

        let mut db = MapDatabase::new(SysInfo::default());
        db.insert(foo, shape_stub.dupe());
        assert_eq!(
            db.lookup_upstream(foo, None, None),
            None,
            "a shape stub is never the module beneath itself"
        );

        db.insert(foo, runtime.dupe());
        assert_eq!(db.lookup(foo, None, None), Some(shape_stub));
        assert_eq!(db.lookup_upstream(foo, None, None), Some(runtime));
    }
}
