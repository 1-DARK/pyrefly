/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cmp::Ordering;
use std::fmt;

use dupe::Dupe;
use pyrefly_util::display::DisplayWith;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;

use crate::env::TypeEnv;
use crate::equality::TypeEq;
use crate::heap::TypeHeap;
use crate::quantified::QuantifiedKind;
use crate::quantified::TParamDecl;
use crate::quantified::TypeVarLike;
use crate::quantified::cmp_type_var_likes;
use crate::type_ord::TypeOrd;
use crate::type_ord::TypeOrdCtx;
use crate::types::Type;

/// A `TypeVarTuple`, identified by its declaration. Its name and position are in the declaration's row and
/// its default is an answer, which a `TypeEnv` reads.
#[derive(Clone, Copy, Dupe, Debug, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct TypeVarTuple {
    decl: TParamDecl,
}

impl Visit<Type> for TypeVarTuple {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a Type)) {}
}

impl VisitMut<Type> for TypeVarTuple {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut Type)) {}
}

impl TypeEq for TypeVarTuple {}

impl TypeOrd for TypeVarTuple {
    fn type_cmp(&self, other: &Self, ctx: &TypeOrdCtx) -> Ordering {
        cmp_type_var_likes(self, other, ctx.env())
    }
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for TypeVarTuple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, env: &(dyn TypeEnv + 'e)) -> fmt::Result {
        write!(f, "{}", self.name(env))
    }
}

impl TypeVarLike for TypeVarTuple {
    fn decl(&self) -> &TParamDecl {
        &self.decl
    }

    fn kind(&self) -> QuantifiedKind {
        QuantifiedKind::TypeVarTuple
    }
}

impl TypeVarTuple {
    pub fn new(decl: TParamDecl) -> Self {
        Self { decl }
    }

    pub fn to_type(&self, heap: &TypeHeap) -> Type {
        heap.mk_type_var_tuple(*self)
    }
}
