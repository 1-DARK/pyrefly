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
use std::hash::Hasher;
use std::sync::LazyLock;

use dupe::Dupe;
use parse_display::Display;
use pyrefly_derive::TypeEq;
use pyrefly_derive::TypeOrd;
use pyrefly_derive::Visit;
use pyrefly_derive::VisitMut;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::qname::QName;
use pyrefly_util::display::DisplayWithCtx;
use pyrefly_util::display::Fmt;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;
use ruff_python_ast::name::Name;

use crate::class::Class;
use crate::class::ClassDefId;
use crate::class::ClassType;
use crate::declaration::DeclarationId;
use crate::dimension::gradual_size;
use crate::env::TypeEnv;
use crate::equality::TypeEq;
use crate::function::FuncDefId;
use crate::function::FuncDefIndex;
use crate::heap::TypeHeap;
use crate::shaped_array::IntTuple;
use crate::stdlib::Stdlib;
use crate::type_alias::TypeAliasIndex;
use crate::type_alias::cmp_type_aliases;
use crate::type_ord::TypeOrd;
use crate::type_ord::TypeOrdCtx;
use crate::type_var::PreInferenceVariance;
use crate::type_var::Restriction;
use crate::types::Type;

/// A type parameter declaration: a PEP 695 type parameter, or the assignment of a legacy
/// `TypeVar`, `ParamSpec` or `TypeVarTuple`, named by its module and its id there. The module is
/// identified by its path as well as its name, because two files can have the same module name,
/// and a type can refer to declarations in a file that its own module name does not resolve to.
/// The flags record whether the declaration writes a bound or constraints and whether it writes a
/// default, so that a declaration without them needs no lookup.
#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TParamDecl {
    pub module: ModuleKey,
    pub id: DeclarationId,
    pub has_restriction: bool,
    pub has_default: bool,
}

impl TypeEq for TParamDecl {}
impl TypeOrd for TParamDecl {}

/// Discriminator for the origin of a `Quantified`, making collisions structurally impossible
/// between quantifieds that share the same anchor but have different origins. It also identifies
/// the declaration or the role that determines the quantified's bound and default.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum QuantifiedOrigin {
    /// A legacy type variable declared by the `TParamDecl`, as a type parameter of the definition
    /// that the anchor names.
    ScopedLegacy(TParamDecl),
    /// A legacy type variable declared by the `TParamDecl`, which solving finds in a type, such as
    /// the value of a type alias or a callable annotation, rather than one that binding finds in
    /// its owner's signature or bases.
    InferredLegacy(TParamDecl),
    /// A PEP 695 type parameter declared by the `TParamDecl`.
    Pep695(TParamDecl),
    /// Synthetic quantified created by pyrefly rather than written in source.
    Synthetic,
    /// The `Self` of `__new__` on an instance of the class that the anchor names. Its bound is the
    /// instance's type, which the quantified stores, because it can be any specialization of the
    /// class.
    SelfOf,
    /// Self in an unbound instance method of the class that the anchor names, whose nominal bound,
    /// which the quantified stores, supplies an inference fallback.
    UnboundMethodSelf,
    /// An inferred receiver shared by an instance method and a classmethod wrapper, bounded by
    /// the gradual instance and class object of the method's class, which the quantified stores.
    MethodReceiver,
    /// A dimension or variadic shape declared by a shape declaration on a class or function.
    ShapeDeclaration {
        /// Whether a value must be given for it.
        required: bool,
    },
    /// Synthetic binder for the parameter of an `IntTuples` mapper.
    MapIntTuplesParameter,
    /// De Bruijn sentinel used only while comparing `MapIntTuples` lambdas.
    NormalizedMapIntTuplesParameter,
}

impl QuantifiedOrigin {
    pub fn synthetic() -> Self {
        Self::Synthetic
    }
}

static UNRESTRICTED: Restriction = Restriction::Unrestricted;
static SHAPE_BOUND: LazyLock<Restriction> =
    LazyLock::new(|| Restriction::Bound(Type::IntTuple(Box::new(IntTuple::shapeless()))));
static MAPPER_BOUND: LazyLock<Restriction> =
    LazyLock::new(|| Restriction::Bound(IntTuple::shapeless().to_shape_arg_type()));
static GRADUAL_SHAPE: LazyLock<Type> =
    LazyLock::new(|| Type::IntTuple(Box::new(IntTuple::shapeless())));
static GRADUAL_SIZE: LazyLock<Type> = LazyLock::new(gradual_size);

impl Restriction {
    /// The restriction of a type parameter that declares none.
    pub fn unrestricted_ref() -> &'static Restriction {
        &UNRESTRICTED
    }
}

/// The definition that a quantified belongs to, named within its module rather than by a source
/// position, so that an edit that only moves code keeps every identity: by the id of the class,
/// function or type alias (see `DefPath`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum QuantifiedAnchor {
    /// A quantified that no definition owns: a synthetic binder whose index alone tells it apart
    /// from the others with the same origin, or a legacy type variable that solving promotes in
    /// a closed `Forall`.
    None,
    Class(ClassDefId),
    Function(FuncDefIndex),
    TypeAlias(TypeAliasIndex),
    /// The parameter of a type-level lambda, by its `LambdaParamId`.
    LambdaParameter(u32),
}

/// A definition that declares PEP 695 type parameters, or that legacy type variables are type
/// parameters of: a class, a function or a type alias.
#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TParamOwner {
    Class(ClassDefId),
    Function(FuncDefIndex),
    TypeAlias(TypeAliasIndex),
}

impl TParamOwner {
    /// The anchor of the quantifieds that the definition owns.
    pub fn anchor(self) -> QuantifiedAnchor {
        match self {
            Self::Class(id) => QuantifiedAnchor::Class(id),
            Self::Function(id) => QuantifiedAnchor::Function(id),
            Self::TypeAlias(id) => QuantifiedAnchor::TypeAlias(id),
        }
    }
}

/// A definition plus an index that disambiguates the quantifieds of the same origin that it owns,
/// such as the position of a type parameter in its definition's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AnchorIndex {
    pub anchor: QuantifiedAnchor,
    pub index: u32,
}

impl AnchorIndex {
    pub fn new(anchor: QuantifiedAnchor, index: u32) -> Self {
        Self { anchor, index }
    }

    pub fn first(anchor: QuantifiedAnchor) -> Self {
        Self { anchor, index: 0 }
    }
}

/// Deterministic identity for a `Quantified`, derived from the definition that owns it. Two
/// quantifieds are the same iff their identity is the same.
///
/// Globally unique because `module` distinguishes cross-module collisions, `anchor` pins the
/// owning definition and index, and `origin` prevents collisions between quantifieds of different
/// kinds at the same anchor. The module is named by its key, its name and path, because two files
/// can have the same module name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct QuantifiedIdentity {
    pub module: ModuleKey,
    pub anchor: AnchorIndex,
    pub origin: QuantifiedOrigin,
}

impl PartialOrd for QuantifiedIdentity {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QuantifiedIdentity {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.module
            .cmp(&other.module)
            .then_with(|| self.anchor.cmp(&other.anchor))
            .then_with(|| self.origin.cmp(&other.origin))
    }
}

impl QuantifiedIdentity {
    pub fn new(module: ModuleKey, anchor: AnchorIndex, origin: QuantifiedOrigin) -> Self {
        Self {
            module,
            anchor,
            origin,
        }
    }
}

// These types are visit leaves. An origin can hold a type that determines a bound, which a visit
// of the quantified does not reach, as it does not reach the bound.
impl<To> Visit<To> for QuantifiedOrigin {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a To)) {}
}
impl<To> VisitMut<To> for QuantifiedOrigin {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut To)) {}
}
impl<To> Visit<To> for AnchorIndex {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a To)) {}
}
impl<To> VisitMut<To> for AnchorIndex {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut To)) {}
}
impl<To> Visit<To> for QuantifiedIdentity {
    const RECURSE_CONTAINS: bool = false;
    fn recurse<'a>(&'a self, _: &mut dyn FnMut(&'a To)) {}
}
impl<To> VisitMut<To> for QuantifiedIdentity {
    const RECURSE_CONTAINS: bool = false;
    fn recurse_mut(&mut self, _: &mut dyn FnMut(&mut To)) {}
}

#[derive(Debug, Clone, Eq)]
#[derive(Visit, VisitMut, TypeEq)]
pub struct Quantified {
    /// Deterministic identity based on source location.
    identity: QuantifiedIdentity,
    pub name: Name,
    pub kind: QuantifiedKind,
    default: Option<Type>,
    restriction: Restriction,
    /// The *declared* variance of this type parameter, as specified by the user.
    /// For function type parameters, variance has no meaning.
    /// We store it here for convenience of our variance inference and checking
    /// infrastructure so it can directly read it from the type.
    variance: PreInferenceVariance,
    /// Qualified owner, e.g. `"mod.func"`, set for function type params to enable
    /// disambiguation in display (e.g. `T@mod.func`).
    pub owner: Option<Name>,
    /// Set when this must either be declared by an enclosing callable or replaced with its
    /// gradual fallback at a type boundary.
    pub needs_finalization: bool,
}

impl Quantified {
    pub fn with_restriction(self, restriction: Restriction) -> Self {
        Self {
            restriction,
            ..self
        }
    }

    pub fn with_needs_finalization(self) -> Self {
        Self {
            needs_finalization: true,
            ..self
        }
    }

    /// The restriction stored in this parameter, for rewriting while the parameter is being built.
    pub fn restriction_mut(&mut self) -> &mut Restriction {
        &mut self.restriction
    }

    /// The default stored in this parameter, for rewriting while the parameter is being built.
    pub fn default_mut(&mut self) -> Option<&mut Type> {
        self.default.as_mut()
    }
}

impl PartialEq for Quantified {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

impl Hash for Quantified {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.identity.hash(state);
    }
}

impl Ord for Quantified {
    fn cmp(&self, other: &Self) -> Ordering {
        // Identity is fully deterministic, so sort on it directly. Unions order their members by
        // `TypeOrd` instead, which compares owners by their definitions rather than their ids.
        self.identity.cmp(&other.identity)
    }
}

/// Quantifieds order by module, then by the definitions that own them, then by their indices in
/// those definitions and their origins. Owners that are classes, functions or type aliases compare
/// as `TypeOrd` compares them.
impl TypeOrd for Quantified {
    fn type_cmp(&self, other: &Self, ctx: &TypeOrdCtx) -> Ordering {
        if self == other {
            return Ordering::Equal;
        }
        let (x, y) = (&self.identity, &other.identity);
        x.module
            .cmp(&y.module)
            .then_with(|| match (x.anchor.anchor, y.anchor.anchor) {
                // The module is the same, and which known class a class is does not change which
                // definition it reads.
                (QuantifiedAnchor::Class(x_class), QuantifiedAnchor::Class(y_class)) => {
                    Class::new(x.module, x_class, None)
                        .type_cmp(&Class::new(y.module, y_class, None), ctx)
                }
                (
                    QuantifiedAnchor::Function(x_function),
                    QuantifiedAnchor::Function(y_function),
                ) => FuncDefId::new(x.module, x_function)
                    .type_cmp(&FuncDefId::new(y.module, y_function), ctx),
                (QuantifiedAnchor::TypeAlias(x_alias), QuantifiedAnchor::TypeAlias(y_alias)) => {
                    cmp_type_aliases(ctx.env(), (x.module, x_alias), (y.module, y_alias))
                }
                (x_anchor, y_anchor) => x_anchor.cmp(&y_anchor),
            })
            .then_with(|| x.anchor.index.cmp(&y.anchor.index))
            .then_with(|| x.origin.cmp(&y.origin))
    }
}

impl PartialOrd for Quantified {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Display)]
#[derive(Visit, VisitMut, TypeEq, TypeOrd)]
pub enum QuantifiedKind {
    TypeVar,
    IntVar,
    ParamSpec,
    TypeVarTuple,
}

impl QuantifiedKind {
    /// The gradual form of a type parameter of this kind that has no default.
    pub fn empty_value(self) -> Type {
        match self {
            QuantifiedKind::TypeVar => Type::any_implicit(),
            QuantifiedKind::IntVar => gradual_size(),
            QuantifiedKind::ParamSpec => Type::Ellipsis,
            QuantifiedKind::TypeVarTuple => Type::any_tuple(),
        }
    }

    fn class_type(self, stdlib: &Stdlib) -> &ClassType {
        match self {
            QuantifiedKind::TypeVar | QuantifiedKind::IntVar => stdlib.type_var(),
            QuantifiedKind::ParamSpec => stdlib.param_spec(),
            QuantifiedKind::TypeVarTuple => stdlib.type_var_tuple(),
        }
    }
}

impl Display for QuantifiedIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}@{:?}[{}]:{:?}",
            self.module.name(),
            self.anchor.anchor,
            self.anchor.index,
            self.origin,
        )
    }
}

/// A legacy type variable, declared with `TypeVar(...)`, `ParamSpec(...)`, or `TypeVarTuple(...)`.
pub trait TypeVarLike {
    fn qname(&self) -> &QName;
    /// The declaration of the variable.
    fn decl(&self) -> TParamDecl;

    fn kind(&self) -> QuantifiedKind;
    fn default(&self) -> Option<&Type>;
    /// The bound or constraints of the variable, which its declaration's answer holds.
    fn restriction<'a>(&'a self, env: &'a dyn TypeEnv) -> &'a Restriction;
    fn variance(&self) -> PreInferenceVariance;
}

impl Quantified {
    pub fn new(
        identity: QuantifiedIdentity,
        name: Name,
        kind: QuantifiedKind,
        default: Option<Type>,
        restriction: Restriction,
        variance: PreInferenceVariance,
    ) -> Self {
        Quantified {
            identity,
            name,
            kind,
            default,
            restriction,
            variance,
            owner: None,
            needs_finalization: false,
        }
    }

    pub fn with_owner(mut self, owner: Name) -> Self {
        self.owner = Some(owner);
        self
    }

    pub fn type_var(
        name: Name,
        identity: QuantifiedIdentity,
        default: Option<Type>,
        restriction: Restriction,
        variance: PreInferenceVariance,
    ) -> Self {
        Self::new(
            identity,
            name,
            QuantifiedKind::TypeVar,
            default,
            restriction,
            variance,
        )
    }

    pub fn from_type_var_like(x: &dyn TypeVarLike, identity: QuantifiedIdentity) -> Self {
        Self::new(
            identity,
            x.qname().id().clone(),
            x.kind(),
            x.default().cloned(),
            Restriction::Unrestricted,
            x.variance(),
        )
    }

    pub fn to_type(self, heap: &TypeHeap) -> Type {
        heap.mk_quantified(self)
    }

    pub fn to_value(self) -> Type {
        Type::QuantifiedValue(Box::new(self))
    }

    pub fn class_type<'a>(&self, stdlib: &'a Stdlib) -> &'a ClassType {
        self.kind.class_type(stdlib)
    }

    pub fn name(&self) -> &Name {
        &self.name
    }

    pub fn kind(&self) -> QuantifiedKind {
        self.kind
    }

    /// Display this type parameter name with the `*`/`**` kind prefix
    /// (e.g. `*Ts` for TypeVarTuple, `**P` for ParamSpec).
    pub fn display_name_with_prefix(&self) -> impl Display + '_ {
        Fmt(move |f| {
            if self.is_param_spec() {
                write!(f, "**")?;
            } else if self.is_type_var_tuple() {
                write!(f, "*")?;
            }
            write!(f, "{}", self.name)
        })
    }

    /// Display this type parameter with its bounds/constraints and default,
    /// in the format used for type parameter lists (e.g. `T: int = str`).
    pub fn display_with_bounds<'a>(&'a self, env: &'a dyn TypeEnv) -> impl Display + 'a {
        Fmt(move |f| {
            write!(f, "{}", self.display_name_with_prefix())?;
            match self.restriction(env) {
                Restriction::Bound(t) => write!(f, ": {}", t.display_with(env))?,
                Restriction::Constraints(ts) => {
                    write!(f, ": (")?;
                    for (i, t) in ts.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{}", t.display_with(env))?;
                    }
                    write!(f, ")")?;
                }
                Restriction::ShapeExtension(extension) => write!(f, ": {extension}")?,
                Restriction::Unrestricted => {}
            }
            if let Some(default) = self.default(env) {
                write!(f, " = {}", default.display_with(env))?;
            }
            Ok(())
        })
    }

    pub fn variance(&self) -> PreInferenceVariance {
        self.variance
    }

    pub fn name_in<'a, E: TypeEnv + ?Sized>(&'a self, _env: &'a E) -> &'a Name {
        &self.name
    }

    /// The bound or constraints of this type parameter.
    pub fn restriction<'a, E: TypeEnv + ?Sized>(&'a self, env: &'a E) -> &'a Restriction {
        match &self.identity.origin {
            QuantifiedOrigin::Pep695(decl)
            | QuantifiedOrigin::ScopedLegacy(decl)
            | QuantifiedOrigin::InferredLegacy(decl) => {
                if decl.has_restriction {
                    env.declared_restriction(decl)
                } else {
                    &UNRESTRICTED
                }
            }
            QuantifiedOrigin::ShapeDeclaration { .. } if self.kind == QuantifiedKind::TypeVar => {
                &SHAPE_BOUND
            }
            QuantifiedOrigin::MapIntTuplesParameter => &MAPPER_BOUND,
            QuantifiedOrigin::ShapeDeclaration { .. } => &UNRESTRICTED,
            QuantifiedOrigin::Synthetic
            | QuantifiedOrigin::SelfOf
            | QuantifiedOrigin::UnboundMethodSelf
            | QuantifiedOrigin::MethodReceiver
            | QuantifiedOrigin::NormalizedMapIntTuplesParameter => env.type_var_restriction(self),
        }
    }

    /// Whether this type parameter declares a default, which needs no lookup.
    pub fn has_default(&self) -> bool {
        match &self.identity.origin {
            QuantifiedOrigin::Pep695(decl)
            | QuantifiedOrigin::ScopedLegacy(decl)
            | QuantifiedOrigin::InferredLegacy(decl) => decl.has_default,
            QuantifiedOrigin::ShapeDeclaration { required } => !required,
            QuantifiedOrigin::SelfOf
            | QuantifiedOrigin::UnboundMethodSelf
            | QuantifiedOrigin::MethodReceiver
            | QuantifiedOrigin::Synthetic
            | QuantifiedOrigin::MapIntTuplesParameter
            | QuantifiedOrigin::NormalizedMapIntTuplesParameter => false,
        }
    }

    /// The default of this type parameter, if it declares one.
    pub fn default<'a, E: TypeEnv + ?Sized>(&'a self, env: &'a E) -> Option<&'a Type> {
        match &self.identity.origin {
            QuantifiedOrigin::Pep695(decl) => decl
                .has_default
                .then(|| env.declared_default(decl))
                .flatten(),
            QuantifiedOrigin::ShapeDeclaration { required: false } => match self.kind {
                QuantifiedKind::TypeVar => Some(&GRADUAL_SHAPE),
                _ => Some(&GRADUAL_SIZE),
            },
            QuantifiedOrigin::ShapeDeclaration { required: true }
            | QuantifiedOrigin::SelfOf
            | QuantifiedOrigin::UnboundMethodSelf
            | QuantifiedOrigin::MethodReceiver
            | QuantifiedOrigin::MapIntTuplesParameter => None,
            QuantifiedOrigin::ScopedLegacy(_)
            | QuantifiedOrigin::InferredLegacy(_)
            | QuantifiedOrigin::Synthetic
            | QuantifiedOrigin::NormalizedMapIntTuplesParameter => env.type_var_default(self),
        }
    }

    pub fn variance_in<E: TypeEnv + ?Sized>(&self, _env: &E) -> PreInferenceVariance {
        self.variance
    }

    /// The restriction stored in this `Quantified`, which `TypeEnv::type_var_restriction`
    /// returns by default.
    pub(crate) fn inline_restriction(&self) -> &Restriction {
        &self.restriction
    }

    /// The default stored in this `Quantified`, which `TypeEnv::type_var_default` returns by
    /// default.
    pub(crate) fn inline_default(&self) -> Option<&Type> {
        self.default.as_ref()
    }

    pub fn is_type_var(&self) -> bool {
        matches!(self.kind, QuantifiedKind::TypeVar | QuantifiedKind::IntVar)
    }

    pub fn is_param_spec(&self) -> bool {
        matches!(self.kind, QuantifiedKind::ParamSpec)
    }

    pub fn is_type_var_tuple(&self) -> bool {
        matches!(self.kind, QuantifiedKind::TypeVarTuple)
    }

    pub fn identity(&self) -> &QuantifiedIdentity {
        &self.identity
    }

    pub(crate) fn normalized_map_int_tuples_parameter_depth(&self) -> Option<u32> {
        (self.identity.origin == QuantifiedOrigin::NormalizedMapIntTuplesParameter)
            .then_some(self.identity.anchor.index)
    }

    /// The gradual form of a type parameter of kind `kind` whose default is `default`: the default
    /// with every type variable in it replaced by its own gradual form.
    pub fn as_gradual_type_helper<E: TypeEnv + ?Sized>(
        kind: QuantifiedKind,
        default: Option<&Type>,
        env: &E,
    ) -> Type {
        default.map_or_else(
            || kind.empty_value(),
            |default| {
                default.clone().transform(&mut |default| match default {
                    Type::TypeVar(t) => {
                        *default =
                            Self::as_gradual_type_helper(QuantifiedKind::TypeVar, t.default(), env)
                    }
                    Type::TypeVarTuple(t) => {
                        *default = Self::as_gradual_type_helper(
                            QuantifiedKind::TypeVarTuple,
                            t.default(),
                            env,
                        )
                    }
                    Type::ParamSpec(p) => {
                        *default = Self::as_gradual_type_helper(
                            QuantifiedKind::ParamSpec,
                            p.default(),
                            env,
                        )
                    }
                    Type::Quantified(q) => {
                        *default = q.as_gradual_type(env);
                    }
                    _ => {}
                })
            },
        )
    }

    pub fn as_gradual_type<E: TypeEnv + ?Sized>(&self, env: &E) -> Type {
        Self::as_gradual_type_helper(self.kind(), self.default(env), env)
    }
}
