/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cmp::Ordering;
use std::fmt;
use std::fmt::Display;
use std::hash::Hash;

use dupe::Dupe;
use pyrefly_derive::TypeEq;
use pyrefly_derive::TypeOrd;
use pyrefly_derive::Visit;
use pyrefly_derive::VisitMut;
use pyrefly_python::qname::QName;
use pyrefly_util::display::DisplayWith;
use pyrefly_util::display::DisplayWithCtx;
use pyrefly_util::display::commas_iter;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;
use ruff_python_ast::name::Name;

use crate::def_path::cmp_defs;
use crate::dimension::gradual_size;
use crate::env::TypeEnv;
use crate::equality::TypeEq;
use crate::heap::TypeHeap;
use crate::quantified::Quantified;
use crate::quantified::QuantifiedKind;
use crate::quantified::TParamDecl;
use crate::simplify::unions;
use crate::type_ord::TypeOrd;
use crate::type_ord::TypeOrdCtx;
use crate::types::Type;

mod flag;
mod shape_extension;

pub use flag::FlagDomain;
pub use flag::FlagMember;
pub use shape_extension::ShapeExtensionRestriction;

/// A legacy type variable, declared with `TypeVar(...)`, `IntVar(...)`, `ParamSpec(...)` or
/// `TypeVarTuple(...)` and identified by its declaration, which also records its kind. Its name and
/// position are in the declaration's row and its bound or constraints, default and variance are
/// answers, which a `TypeEnv` reads.
#[derive(Clone, Copy, Dupe, Debug, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct TypeVar {
    decl: TParamDecl,
}

// This is a lie, we do have types in the bound position
impl Visit<Type> for TypeVar {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a Type)) {}
}

impl VisitMut<Type> for TypeVar {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut Type)) {}
}

impl TypeEq for TypeVar {}

/// Type variables order as classes do: by name, then by module, then by the path of their
/// declarations (see `cmp_defs`). Ids are not compared.
impl TypeOrd for TypeVar {
    fn type_cmp(&self, other: &Self, ctx: &TypeOrdCtx) -> Ordering {
        if self.decl == other.decl {
            return Ordering::Equal;
        }
        let x_row = ctx.env().declaration(self.decl.module, self.decl.id);
        let y_row = ctx.env().declaration(other.decl.module, other.decl.id);
        cmp_defs(
            (self.decl.module, &x_row.qname, x_row.path_index),
            (other.decl.module, &y_row.qname, y_row.path_index),
        )
    }
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for TypeVar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, env: &(dyn TypeEnv + 'e)) -> fmt::Result {
        write!(f, "{}", self.name(env))
    }
}

/// The kind of restriction that a type parameter declaration writes, which binding finds from the
/// declaration's syntax. Solving evaluates the restriction itself
/// (`TypeEnv::declared_restriction`), so the kind tells which restriction a declaration has
/// without evaluating it.
#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RestrictionKind {
    /// No bound and no constraints.
    Unrestricted,
    /// A bound or constraints, which never evaluate to a shape-extension restriction.
    Ordinary,
    /// A `shape_extensions.Flag` bound, which evaluates to a `Flag` restriction, or to no
    /// restriction if its domain is invalid.
    Flag,
    /// A `shape_extensions.Index` bound, which evaluates to an `Index` restriction.
    Index,
    /// A `shape_extensions.NamedInts` bound, which evaluates to a `NamedInts` restriction.
    NamedInts,
}

impl RestrictionKind {
    pub fn is_restricted(self) -> bool {
        self != Self::Unrestricted
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[derive(Visit, VisitMut, TypeEq, TypeOrd)]
pub enum Restriction {
    Constraints(Vec<Type>),
    Bound(Type),
    /// An upper bound whose inference policy is defined by the experimental shape extensions.
    ShapeExtension(ShapeExtensionRestriction),
    Unrestricted,
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for Restriction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, env: &(dyn TypeEnv + 'e)) -> fmt::Result {
        match self {
            Self::Bound(t) => write!(f, "Bound({})", t.display_with(env)),
            Self::Constraints(ts) => write!(
                f,
                "Constraints({})",
                commas_iter(|| ts.iter().map(|t| t.display_with(env)))
            ),
            Self::ShapeExtension(extension) => write!(f, "ShapeExtension({extension})"),
            Self::Unrestricted => write!(f, "Unrestricted"),
        }
    }
}

impl Restriction {
    /// The types that this restriction mentions.
    pub(crate) fn as_types(&self) -> &[Type] {
        match self {
            Self::Bound(t) => std::slice::from_ref(t),
            Self::Constraints(ts) => ts,
            Self::ShapeExtension(_) | Self::Unrestricted => &[],
        }
    }

    pub fn is_restricted(&self) -> bool {
        matches!(
            self,
            Self::Bound(_) | Self::Constraints(_) | Self::ShapeExtension(_)
        )
    }

    /// This restriction as an upper bound for a type parameter of kind `kind`.
    pub fn as_type(&self, env: &dyn TypeEnv, heap: &TypeHeap, kind: QuantifiedKind) -> Type {
        match self {
            Self::Bound(t) => t.clone(),
            Self::Constraints(ts) => unions(ts.clone(), env, heap),
            Self::ShapeExtension(extension) => extension.upper_bound(env, heap),
            Self::Unrestricted => match kind {
                QuantifiedKind::TypeVar => env.stdlib().object().clone().to_type(),
                QuantifiedKind::IntVar => gradual_size(),
                QuantifiedKind::ParamSpec => Type::Ellipsis,
                QuantifiedKind::TypeVarTuple => Type::any_tuple(),
            },
        }
    }
}

impl Quantified {
    /// The upper bound of this type parameter as a type.
    pub fn upper_bound(&self, env: &dyn TypeEnv, heap: &TypeHeap) -> Type {
        self.restriction(env).as_type(env, heap, self.kind())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[derive(Visit, VisitMut, TypeEq, TypeOrd)]
pub enum PreInferenceVariance {
    Covariant,
    Contravariant,
    Invariant,
    Undefined,
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for PreInferenceVariance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, _: &(dyn TypeEnv + 'e)) -> fmt::Result {
        Display::fmt(self, f)
    }
}

impl Display for PreInferenceVariance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PreInferenceVariance::Covariant => write!(f, "covariant"),
            PreInferenceVariance::Contravariant => write!(f, "contravariant"),
            PreInferenceVariance::Invariant => write!(f, "invariant"),
            PreInferenceVariance::Undefined => write!(f, "undefined"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[derive(Visit, VisitMut, TypeEq, TypeOrd)]
pub enum Variance {
    Covariant,
    Contravariant,
    Invariant,
    Bivariant,
}

impl Variance {
    pub fn union(self, other: Variance) -> Variance {
        use Variance::*;

        match (self, other) {
            (Bivariant, x) | (x, Bivariant) => x,
            (Covariant, Covariant) => Covariant,
            (Contravariant, Contravariant) => Contravariant,
            _ => Invariant,
        }
    }
}

impl Variance {
    pub fn compose(self, other: Variance) -> Variance {
        use Variance::*;

        match (self, other) {
            (Bivariant, x) | (x, Bivariant) => x,
            (Invariant, _) | (_, Invariant) => Invariant,
            (Covariant, Covariant) | (Contravariant, Contravariant) => Covariant,
            _ => Contravariant,
        }
    }
}

impl Variance {}

impl Display for Variance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Variance::Covariant => write!(f, "covariant"),
            Variance::Contravariant => write!(f, "contravariant"),
            Variance::Invariant => write!(f, "invariant"),
            Variance::Bivariant => write!(f, "bivariant"),
        }
    }
}

impl TypeVar {
    /// The type variable that `decl` declares, whose kind it records.
    pub fn new(decl: TParamDecl) -> Self {
        Self { decl }
    }

    /// The declaration of the variable.
    pub fn decl(&self) -> &TParamDecl {
        &self.decl
    }

    pub fn kind(&self) -> QuantifiedKind {
        self.decl.kind
    }

    /// The variable's qualified name and position, which its declaration's row holds.
    pub fn qname<'a>(&self, env: &'a dyn TypeEnv) -> &'a QName {
        &env.declaration(self.decl.module, self.decl.id).qname
    }

    /// The variable's name.
    pub fn name<'a>(&self, env: &'a dyn TypeEnv) -> &'a Name {
        self.qname(env).id()
    }

    /// The default of the variable, which its declaration's answer holds.
    pub fn default<'a>(&'a self, env: &'a dyn TypeEnv) -> Option<&'a Type> {
        self.decl.default(env)
    }

    /// The gradual form of the variable: its default with every type variable in it replaced by
    /// its own gradual form, stopping at this variable, as `Quantified::as_gradual_type` does.
    pub fn as_gradual_type(&self, env: &dyn TypeEnv) -> Type {
        Quantified::gradual_type_of_default(
            self.kind(),
            self.default(env),
            &mut vec![self.decl],
            env,
        )
    }

    /// The bound or constraints of the variable, which its declaration's answer holds.
    pub fn restriction<'a>(&'a self, env: &'a dyn TypeEnv) -> &'a Restriction {
        self.decl.restriction(env)
    }

    /// The kind of restriction that the variable's declaration writes, which needs no lookup.
    pub fn restriction_kind(&self) -> RestrictionKind {
        self.decl.restriction_kind
    }

    /// The domain of the variable's `Flag` bound, if it has a valid one.
    pub fn flag_domain(&self, env: &dyn TypeEnv) -> Option<FlagDomain> {
        self.decl.flag_domain(env)
    }

    /// The variance of the variable, which its declaration's answer holds if it declares one.
    pub fn variance(&self, env: &dyn TypeEnv) -> PreInferenceVariance {
        self.decl.variance(env)
    }

    pub fn to_type(&self, heap: &TypeHeap) -> Type {
        heap.mk_type_var(*self)
    }

    /// The upper bound of this legacy TypeVar as a type.
    pub fn upper_bound(&self, env: &dyn TypeEnv, heap: &TypeHeap) -> Type {
        self.restriction(env).as_type(env, heap, self.kind())
    }
}
