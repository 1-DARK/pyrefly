/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cmp::Ordering;
use std::fmt;

use dupe::Dupe;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::qname::QName;
use pyrefly_util::display::DisplayWith;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;
use ruff_python_ast::Identifier;
use ruff_python_ast::name::Name;

use crate::declaration::DeclarationId;
use crate::def_path::cmp_def_paths;
use crate::env::TypeEnv;
use crate::equality::TypeEq;
use crate::heap::TypeHeap;
use crate::type_ord::TypeOrd;
use crate::type_ord::TypeOrdCtx;
use crate::types::Type;

/// A sentinel created by a `Sentinel` call, identified by its module and its declaration there.
/// Its binding facts are in its declaration's row and its name is a solved fact, both of which a
/// `TypeEnv` reads, so a type holds nothing that an edit elsewhere in the module can change.
#[derive(Clone, Copy, Dupe, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sentinel {
    module: ModuleKey,
    declaration: DeclarationId,
}

impl Visit<Type> for Sentinel {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a Type)) {}
}

impl VisitMut<Type> for Sentinel {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut Type)) {}
}

impl TypeEq for Sentinel {}

/// Sentinels order as classes and functions do: by name, then by module, then by the path of
/// their declarations (see `cmp_def_paths`). Ids are not compared. The name is the one in the
/// declaration's row, the variable that the sentinel is assigned to, so that ordering never solves
/// a sentinel's name: the solver sorts unions while it holds its variables lock.
impl TypeOrd for Sentinel {
    fn type_cmp(&self, other: &Self, ctx: &TypeOrdCtx) -> Ordering {
        if self == other {
            return Ordering::Equal;
        }
        let env = ctx.env();
        let (x, y) = (
            env.declaration(self.module, self.declaration),
            env.declaration(other.module, other.declaration),
        );
        x.qname
            .id()
            .cmp(y.qname.id())
            .then_with(|| self.module.cmp(&other.module))
            .then_with(|| cmp_def_paths(&x.qname, x.path_index, &y.qname, y.path_index))
    }
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for Sentinel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, env: &(dyn TypeEnv + 'e)) -> fmt::Result {
        write!(f, "{}", self.name(env))
    }
}

impl Sentinel {
    pub fn new(module: ModuleKey, declaration: DeclarationId) -> Self {
        Self {
            module,
            declaration,
        }
    }

    pub fn module(&self) -> ModuleKey {
        self.module
    }

    /// The declaration of the sentinel in its module.
    pub fn declaration(&self) -> DeclarationId {
        self.declaration
    }

    /// The sentinel's name, which its `Sentinel` call gives.
    pub fn name<'a>(&self, env: &'a dyn TypeEnv) -> &'a Name {
        env.sentinel_name(self)
    }

    /// The sentinel's qualified name: its name, in the scope and at the position of its
    /// declaration.
    pub fn qname(&self, env: &dyn TypeEnv) -> QName {
        let row = &env.declaration(self.module, self.declaration).qname;
        QName::new(
            Identifier::new(self.name(env).clone(), row.range()),
            row.parent().dupe(),
            row.module().dupe(),
        )
    }

    pub fn to_type(&self, heap: &TypeHeap) -> Type {
        heap.mk_sentinel(*self)
    }
}

/// The answer that names a sentinel (see `TypeEnv::sentinel_name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentinelName(pub Name);

impl TypeEq for SentinelName {}

impl Visit<Type> for SentinelName {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a Type)) {}
}

impl VisitMut<Type> for SentinelName {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut Type)) {}
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for SentinelName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, _: &(dyn TypeEnv + 'e)) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
