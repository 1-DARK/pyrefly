/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::path::PathBuf;

use dupe::Dupe;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::module_path::ModulePathDetails;
use pyrefly_python::qname::QName;
use pyrefly_types::env::TypeEnv;
use pyrefly_types::types::Type;
use starlark_map::small_map::SmallMap;
#[cfg(not(target_arch = "wasm32"))]
use tracing::warn;

#[cfg(not(target_arch = "wasm32"))]
use crate::module::bundled::BundledStub;
#[cfg(not(target_arch = "wasm32"))]
use crate::module::third_party::get_bundled_third_party;
#[cfg(not(target_arch = "wasm32"))]
use crate::module::typeshed::typeshed;
#[cfg(not(target_arch = "wasm32"))]
use crate::module::typeshed_third_party::typeshed_third_party;

/// Convert to a path we can show to the user. The contents may not match the disk, but it has
/// to be basically right.
pub(crate) fn to_real_path(path: &ModulePath) -> Option<PathBuf> {
    match path.details() {
        ModulePathDetails::FileSystem(path)
        | ModulePathDetails::Memory(path)
        | ModulePathDetails::Namespace(path) => Some(path.to_path_buf()),
        #[cfg(target_arch = "wasm32")]
        ModulePathDetails::BundledTypeshed(_)
        | ModulePathDetails::BundledTypeshedThirdParty(_)
        | ModulePathDetails::BundledThirdParty(_) => None,
        #[cfg(not(target_arch = "wasm32"))]
        ModulePathDetails::BundledTypeshed(path) => {
            let typeshed = typeshed().ok()?;
            let typeshed_path = match typeshed.materialized_path_on_disk() {
                Ok(typeshed_path) => Some(typeshed_path),
                Err(err) => {
                    warn!("Builtins unable to be loaded on disk, {}", err);
                    None
                }
            }?;
            Some(typeshed_path.join(&**path))
        }
        #[cfg(not(target_arch = "wasm32"))]
        ModulePathDetails::BundledTypeshedThirdParty(path) => {
            let typeshed_third_party = typeshed_third_party().ok()?;
            let typeshed_path = match typeshed_third_party.materialized_path_on_disk() {
                Ok(typeshed_path) => Some(typeshed_path),
                Err(err) => {
                    warn!("Third Party Stubs unable to be loaded on disk, {}", err);
                    None
                }
            }?;
            Some(typeshed_path.join(&**path))
        }
        #[cfg(not(target_arch = "wasm32"))]
        ModulePathDetails::BundledThirdParty(path) => {
            let bundled_third_party = get_bundled_third_party().ok()?;
            let bundled_path = match bundled_third_party.materialized_path_on_disk() {
                Ok(bundled_path) => Some(bundled_path),
                Err(err) => {
                    warn!(
                        "Bundled Third Party Stubs unable to be loaded on disk, {}",
                        err
                    );
                    None
                }
            }?;
            Some(bundled_path.join(&**path))
        }
    }
}

pub(crate) fn collect_symbol_def_paths(env: &dyn TypeEnv, t: &Type) -> Vec<(QName, PathBuf)> {
    // A type can name a definition more than once, so keep one entry per location.
    let mut definitions = SmallMap::new();
    t.universe(&mut |t| {
        if let Some(qname) = t.qname(env) {
            definitions
                .entry((qname.module_path().dupe(), qname.range()))
                .or_insert(qname);
        }
    });
    definitions
        .into_iter()
        .map(|(_, qname)| {
            let module_path = qname.module_path();
            let file_path = match module_path.details() {
                ModulePathDetails::BundledTypeshed(_)
                | ModulePathDetails::BundledTypeshedThirdParty(_)
                | ModulePathDetails::BundledThirdParty(_) => {
                    to_real_path(module_path).unwrap_or_else(|| module_path.as_path().to_path_buf())
                }
                _ => module_path.as_path().to_path_buf(),
            };
            (qname.clone(), file_path)
        })
        .collect()
}
