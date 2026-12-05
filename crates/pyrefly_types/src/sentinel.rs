/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fmt;
use std::fmt::Display;
use std::hash::Hash;

use dupe::Dupe;
use pyrefly_derive::TypeEq;
use pyrefly_python::qname::QName;
use pyrefly_util::arc_id::ArcId;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;

use crate::declaration::DeclarationId;
use crate::equality::TypeEq;
use crate::equality::TypeEqCtx;
use crate::heap::TypeHeap;
use crate::types::Type;

/// Used to represent Sentinel calls. Each Sentinel is unique, so use the ArcId to separate them.
#[derive(Clone, Dupe, Debug, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct Sentinel(ArcId<SentinelInner>);

#[derive(Debug, PartialEq, TypeEq, Eq, Ord, PartialOrd)]
struct SentinelInner {
    qname: QName,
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

impl Display for Sentinel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.qname.id())
    }
}

impl Sentinel {
    pub fn new(qname: QName, declaration: DeclarationId) -> Self {
        Self(ArcId::new(SentinelInner { qname, declaration }))
    }

    pub fn qname(&self) -> &QName {
        &self.0.qname
    }

    /// The declaration of the sentinel in its module.
    pub fn declaration(&self) -> DeclarationId {
        self.0.declaration
    }

    pub fn to_type(&self, heap: &TypeHeap) -> Type {
        heap.mk_sentinel(self.dupe())
    }

    pub fn type_eq_inner(&self, other: &Self, ctx: &mut TypeEqCtx) -> bool {
        self.0.type_eq(&other.0, ctx)
    }
}
