/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Not;

#[cfg(test)]
use dupe::Dupe;
use pyrefly_types::class::Class;
use pyrefly_types::class::ClassType;
use pyrefly_types::display::TypeDisplayContext;
use pyrefly_types::env::TypeEnv;
use pyrefly_types::heap::TypeHeap;
use pyrefly_types::quantified::Quantified;
use pyrefly_types::type_alias::TypeAliasData;
use pyrefly_types::type_var::Restriction;
use pyrefly_types::type_var::ShapeExtensionRestriction;
use pyrefly_types::types::Type;
use serde::Serialize;

use crate::report::pysa::ModuleContext;
use crate::report::pysa::class::ClassRef;
use crate::report::pysa::context::ModuleAnswersContext;

/// Modifier that was stripped from a type to extract the underlying class.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum TypeModifier {
    Optional,               // Optional[T]
    Coroutine,              // Coroutine[<...>]
    Awaitable,              // Awaitable[T]
    TypeVariableBound,      // TypeVar(.., bound=T)
    TypeVariableConstraint, // TypeVar("T", ..., ...)
    Type,                   // type[T]
}

/// A class reference along with the modifiers that were stripped to extract it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ClassWithModifiers {
    pub(crate) class: ClassRef,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) modifiers: Vec<TypeModifier>,
}

impl ClassWithModifiers {
    pub(crate) fn new(class: ClassRef) -> ClassWithModifiers {
        ClassWithModifiers {
            class,
            modifiers: Vec::new(),
        }
    }
}

// List of class names that a type refers to, after stripping Optional and Awaitable.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash)]
pub(crate) struct ClassNamesFromType {
    pub(crate) classes: Vec<ClassWithModifiers>,
    // Is there an element (after stripping) that isn't a class name?
    #[serde(skip_serializing_if = "<&bool>::not")]
    pub(crate) is_exhaustive: bool,
}

/// Information needed from Pysa about a type.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash)]
pub(crate) struct PysaType {
    // Pretty string representation of the type. Usually meant for the user.
    pub(crate) string: String,

    // Whether the type is a bool/int/float/enum, after stripping Optional and Awaitable.
    #[serde(flatten)]
    pub(crate) scalar_type_properties: ScalarTypeProperties,

    #[serde(skip_serializing_if = "ClassNamesFromType::skip_serializing")]
    pub(crate) class_names: ClassNamesFromType,
}

impl ClassNamesFromType {
    pub(crate) fn from_class(class: &Class, context: &ModuleContext) -> ClassNamesFromType {
        ClassNamesFromType {
            classes: vec![ClassWithModifiers::new(ClassRef::from_class(
                class, context,
            ))],
            is_exhaustive: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn from_classes(
        class_names: Vec<ClassRef>,
        is_exhaustive: bool,
    ) -> ClassNamesFromType {
        ClassNamesFromType {
            classes: class_names
                .into_iter()
                .map(ClassWithModifiers::new)
                .collect(),
            is_exhaustive,
        }
    }

    pub(crate) fn not_a_class() -> ClassNamesFromType {
        ClassNamesFromType {
            classes: vec![],
            is_exhaustive: false,
        }
    }

    fn skip_serializing(&self) -> bool {
        self.classes.is_empty()
    }

    pub(crate) fn prepend_optional(self) -> ClassNamesFromType {
        self.prepend_modifier(TypeModifier::Optional)
    }

    pub(crate) fn prepend_awaitable(self) -> ClassNamesFromType {
        self.prepend_modifier(TypeModifier::Awaitable)
    }

    fn prepend_coroutine(self) -> ClassNamesFromType {
        self.prepend_modifier(TypeModifier::Coroutine)
    }

    pub(crate) fn prepend_typevar_bound(self) -> ClassNamesFromType {
        self.prepend_modifier(TypeModifier::TypeVariableBound)
    }

    pub(crate) fn prepend_typevar_constraint(self) -> ClassNamesFromType {
        self.prepend_modifier(TypeModifier::TypeVariableConstraint)
    }

    pub(crate) fn prepend_modifier(mut self, modifier: TypeModifier) -> ClassNamesFromType {
        for class in &mut self.classes {
            class.modifiers.insert(0, modifier);
        }
        self
    }

    fn join_with(mut self, other: ClassNamesFromType) -> ClassNamesFromType {
        self.classes.extend(other.classes);
        self.is_exhaustive &= other.is_exhaustive;
        self
    }

    fn sort_and_dedup(mut self) -> ClassNamesFromType {
        self.classes.sort();
        self.classes.dedup();
        self
    }
}

pub(crate) fn string_for_type(env: &dyn TypeEnv, type_: &Type) -> String {
    let mut ctx = TypeDisplayContext::new(env, &[type_]);
    ctx.always_display_module_name_except_builtins();
    ctx.display(type_).to_string()
}

fn strip_self_type(heap: &TypeHeap, mut ty: Type) -> Type {
    ty.transform_mut(&mut |t| {
        if let Type::SelfType(cls) = t {
            *t = heap.mk_class_type(cls.clone());
        }
    });
    ty
}

fn strip_optional(type_: &Type) -> Option<&Type> {
    match type_ {
        Type::Union(u) if u.members.len() == 2 && u.members[0].is_none() => Some(&u.members[1]),
        Type::Union(u) if u.members.len() == 2 && u.members[1].is_none() => Some(&u.members[0]),
        _ => None,
    }
}

fn strip_awaitable<'a>(type_: &'a Type, context: &ModuleContext) -> Option<&'a Type> {
    match type_ {
        Type::ClassType(class_type)
            if class_type.class_object() == context.answers_context.stdlib.awaitable_object()
                && class_type.targs().as_slice().len() == 1 =>
        {
            Some(&class_type.targs().as_slice()[0])
        }
        _ => None,
    }
}

fn strip_coroutine<'a>(type_: &'a Type, context: &ModuleContext) -> Option<&'a Type> {
    let stdlib = &context.answers_context.stdlib;
    match type_ {
        Type::ClassType(class_type)
            if (class_type.class_object() == stdlib.coroutine_object()
                || class_type.class_object() == stdlib.coroutine_type_object())
                && class_type.targs().as_slice().len() >= 3 =>
        {
            Some(&class_type.targs().as_slice()[2])
        }
        _ => None,
    }
}

enum TypeVariableRestriction {
    Bound(Type),
    Constraints(Vec<Type>),
    ShapeExtension(ShapeExtensionRestriction),
}

fn strip_typevar(type_: &Type, env: &dyn TypeEnv) -> Option<TypeVariableRestriction> {
    match type_ {
        Type::Quantified(quantified) if Quantified::is_type_var(quantified) => {
            match quantified.restriction(env) {
                Restriction::Bound(type_) => Some(TypeVariableRestriction::Bound(type_.clone())),
                Restriction::Constraints(constraints) => {
                    Some(TypeVariableRestriction::Constraints(constraints.clone()))
                }
                Restriction::ShapeExtension(extension) => {
                    Some(TypeVariableRestriction::ShapeExtension(extension.clone()))
                }
                Restriction::Unrestricted => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn has_superclass(class: &Class, want: &Class, context: &ModuleContext) -> bool {
    context
        .resolver
        .with_solver("pysa_has_superclass", |solver| {
            solver.type_order().has_superclass(class, want)
        })
        .unwrap()
}

fn compact_alias_shape(ty: &Type, context: &ModuleContext) -> Option<Type> {
    let Type::UntypedAlias(data) = ty else {
        return None;
    };
    let TypeAliasData::Ref(alias) = data.as_ref() else {
        return None;
    };
    if !alias.compact_tuple {
        return None;
    }
    let body = context
        .resolver
        .type_env()
        .raw_monomorphic_alias_body(alias)?;
    // Pysa classifies a concrete tuple by its outer `tuple` class, never by
    // its elements. Scalar flags only describe the outer type as well, so a
    // compact tuple cannot inherit flags from a scalar leaf. Bare scalar
    // aliases still use ordinary preprocessing, including literal promotion.
    match body {
        Type::Tuple(_) => Some(Type::ClassType(ClassType::new(
            *context.answers_context.stdlib.tuple_object(),
            Default::default(),
        ))),
        Type::ClassType(_) | Type::Literal(_) | Type::LiteralString(_) | Type::None => {
            Some(preprocess_type(body, &context.answers_context))
        }
        _ => None,
    }
}

fn is_scalar_type(get: &Type, want: &Class, context: &ModuleContext) -> bool {
    if let Some(shape) = compact_alias_shape(get, context) {
        return is_scalar_type(&shape, want, context);
    }
    if let Some(inner) = strip_optional(get) {
        return is_scalar_type(inner, want, context);
    }
    if let Some(inner) = strip_awaitable(get, context) {
        return is_scalar_type(inner, want, context);
    }
    if let Some(inner) = strip_coroutine(get, context) {
        return is_scalar_type(inner, want, context);
    }
    if let Some(type_variable_restriction) = strip_typevar(get, context.resolver.type_env()) {
        return match type_variable_restriction {
            TypeVariableRestriction::Bound(inner) => is_scalar_type(&inner, want, context),
            TypeVariableRestriction::Constraints(inners) => inners
                .iter()
                .any(|inner| is_scalar_type(inner, want, context)),
            TypeVariableRestriction::ShapeExtension(extension) => extension
                .upper_bound_members(&context.answers_context.stdlib)
                .iter()
                .any(|inner| is_scalar_type(inner, want, context)),
        };
    }
    match get {
        Type::ClassType(class_type) => has_superclass(class_type.class_object(), want, context),
        Type::TypeAlias(data) if let TypeAliasData::Value(alias) = &**data => {
            is_scalar_type(&alias.as_type(), want, context)
        }
        _ => false,
    }
}

fn get_classes_of_type(type_: &Type, context: &ModuleContext) -> ClassNamesFromType {
    if let Some(shape) = compact_alias_shape(type_, context) {
        return get_classes_of_type(&shape, context);
    }
    if let Some(inner) = strip_optional(type_) {
        return get_classes_of_type(inner, context).prepend_optional();
    }
    if let Some(inner) = strip_awaitable(type_, context) {
        return get_classes_of_type(inner, context).prepend_awaitable();
    }
    if let Some(inner) = strip_coroutine(type_, context) {
        return get_classes_of_type(inner, context).prepend_coroutine();
    }
    if let Some(type_variable_restriction) = strip_typevar(type_, context.resolver.type_env()) {
        return match type_variable_restriction {
            TypeVariableRestriction::Bound(inner) => {
                get_classes_of_type(&inner, context).prepend_typevar_bound()
            }
            TypeVariableRestriction::Constraints(inners) => inners
                .iter()
                .map(|inner| get_classes_of_type(inner, context).prepend_typevar_constraint())
                .reduce(|acc, next| acc.join_with(next))
                .unwrap()
                .sort_and_dedup(),
            TypeVariableRestriction::ShapeExtension(extension) => extension
                .upper_bound_members(&context.answers_context.stdlib)
                .iter()
                .map(|inner| get_classes_of_type(inner, context).prepend_typevar_bound())
                .reduce(|acc, next| acc.join_with(next))
                .expect("a shape-extension restriction always has at least one upper-bound type")
                .sort_and_dedup(),
        };
    }
    // No need to strip ReadOnly[], it is already stripped by pyrefly.
    match type_ {
        Type::ClassType(class_type) => {
            ClassNamesFromType::from_class(class_type.class_object(), context)
        }
        Type::ClassDef(class) => {
            ClassNamesFromType::from_class(class, context).prepend_modifier(TypeModifier::Type)
        }
        Type::SpecializedClassDef(class_type) => {
            ClassNamesFromType::from_class(class_type.class_object(), context)
                .prepend_modifier(TypeModifier::Type)
        }
        Type::Type(inner) if let Type::ClassType(class_type) = &**inner => {
            ClassNamesFromType::from_class(class_type.class_object(), context)
                .prepend_modifier(TypeModifier::Type)
        }
        Type::Type(inner)
            if let Type::Union(inner_union) = &**inner
                && !inner_union.members.is_empty() =>
        {
            inner_union
                .members
                .iter()
                .map(|inner| match inner {
                    Type::ClassType(class_type) => {
                        ClassNamesFromType::from_class(class_type.class_object(), context)
                            .prepend_modifier(TypeModifier::Type)
                    }
                    _ => ClassNamesFromType::not_a_class(),
                })
                .reduce(|acc, next| acc.join_with(next))
                .expect("expected at least one element in union")
                .sort_and_dedup()
        }
        Type::Tuple(_) => {
            ClassNamesFromType::from_class(context.answers_context.stdlib.tuple_object(), context)
        }
        Type::AnonymousTypedDict(_) => {
            ClassNamesFromType::from_class(context.answers_context.stdlib.dict_object(), context)
        }
        Type::Union(u) if !u.members.is_empty() => u
            .members
            .iter()
            .map(|inner| get_classes_of_type(inner, context))
            .reduce(|acc, next| acc.join_with(next))
            .unwrap()
            .sort_and_dedup(),
        Type::TypeAlias(data) if let TypeAliasData::Value(alias) = &**data => {
            get_classes_of_type(&alias.as_type(), context)
        }
        _ => ClassNamesFromType::not_a_class(),
    }
}

/// Apply normalization to a type before exporting it to Pysa.
pub(crate) fn preprocess_type(type_: &Type, context: &ModuleAnswersContext) -> Type {
    let type_ = type_.clone();
    // Promote `Literal[..]` into `str` or `int`.
    let type_ = type_.promote(&context.stdlib);
    strip_self_type(context.answers.heap(), type_)
}

impl PysaType {
    #[cfg(test)]
    pub(crate) fn new(string: String, class_names: ClassNamesFromType) -> PysaType {
        PysaType {
            string,
            scalar_type_properties: ScalarTypeProperties {
                is_bool: false,
                is_int: false,
                is_float: false,
                is_enum: false,
            },
            class_names,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_is_bool(mut self, is_bool: bool) -> PysaType {
        self.scalar_type_properties.is_bool = is_bool;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_is_int(mut self, is_int: bool) -> PysaType {
        self.scalar_type_properties.is_int = is_int;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_is_float(mut self, is_float: bool) -> PysaType {
        self.scalar_type_properties.is_float = is_float;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_is_enum(mut self, is_enum: bool) -> PysaType {
        self.scalar_type_properties.is_enum = is_enum;
        self
    }

    pub(crate) fn from_type(type_: &Type, context: &ModuleContext) -> PysaType {
        let type_ = preprocess_type(type_, &context.answers_context);
        let string = string_for_type(context.resolver.type_env(), &type_);

        PysaType {
            string,
            scalar_type_properties: ScalarTypeProperties::from_preprocessed_type(&type_, context),
            class_names: get_classes_of_type(&type_, context),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_class_type(class_type: &ClassType, context: &ModuleContext) -> PysaType {
        PysaType::from_type(&Type::ClassType(class_type.clone()), context)
    }

    #[cfg(test)]
    pub(crate) fn from_class(class: &Class, context: &ModuleContext) -> PysaType {
        PysaType::from_type(
            &Type::ClassType(ClassType::new(class.dupe(), Default::default())),
            context,
        )
    }

    #[cfg(test)]
    pub(crate) fn any_implicit() -> PysaType {
        PysaType {
            string: "Unknown".to_owned(),
            scalar_type_properties: ScalarTypeProperties::none(),
            class_names: ClassNamesFromType::not_a_class(),
        }
    }

    #[cfg(test)]
    pub(crate) fn none() -> PysaType {
        PysaType {
            string: "None".to_owned(),
            scalar_type_properties: ScalarTypeProperties::none(),
            class_names: ClassNamesFromType::not_a_class(),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Copy, Hash, PartialOrd, Ord)]
pub(crate) struct ScalarTypeProperties {
    // Whether the type is a bool/int/float/enum, after stripping Optional and Awaitable.
    #[serde(skip_serializing_if = "<&bool>::not")]
    pub(crate) is_bool: bool,
    #[serde(skip_serializing_if = "<&bool>::not")]
    pub(crate) is_int: bool,
    #[serde(skip_serializing_if = "<&bool>::not")]
    pub(crate) is_float: bool,
    #[serde(skip_serializing_if = "<&bool>::not")]
    pub(crate) is_enum: bool,
}

impl ScalarTypeProperties {
    pub(crate) fn from_type(type_: &Type, context: &ModuleContext) -> ScalarTypeProperties {
        let type_ = preprocess_type(type_, &context.answers_context);
        Self::from_preprocessed_type(&type_, context)
    }

    fn from_preprocessed_type(type_: &Type, context: &ModuleContext) -> ScalarTypeProperties {
        ScalarTypeProperties {
            is_bool: is_scalar_type(
                type_,
                context.answers_context.stdlib.bool().class_object(),
                context,
            ),
            is_int: is_scalar_type(
                type_,
                context.answers_context.stdlib.int().class_object(),
                context,
            ),
            is_float: is_scalar_type(
                type_,
                context.answers_context.stdlib.float().class_object(),
                context,
            ),
            is_enum: is_scalar_type(
                type_,
                context.answers_context.stdlib.enum_class().class_object(),
                context,
            ),
        }
    }

    pub(crate) fn none() -> ScalarTypeProperties {
        ScalarTypeProperties {
            is_bool: false,
            is_int: false,
            is_float: false,
            is_enum: false,
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub(crate) fn is_none(&self) -> bool {
        *self == Self::none()
    }

    #[cfg(test)]
    pub(crate) fn int() -> ScalarTypeProperties {
        ScalarTypeProperties {
            is_bool: false,
            is_int: true,
            is_float: false,
            is_enum: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn bool() -> ScalarTypeProperties {
        ScalarTypeProperties {
            is_bool: true,
            is_int: true,
            is_float: false,
            is_enum: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn float() -> ScalarTypeProperties {
        ScalarTypeProperties {
            is_bool: false,
            is_int: false,
            is_float: true,
            is_enum: false,
        }
    }
}

pub(crate) fn is_callable_like(ty: &Type) -> bool {
    match ty {
        Type::Function(_) => true,
        Type::Callable(_) => true,
        Type::BoundMethod(_) => true,
        Type::Overload(_) => true,
        Type::Union(u) => {
            u.members.iter().any(is_callable_like)
                && u.members
                    .iter()
                    .all(|ty| ty.is_none() || ty.is_any() || is_callable_like(ty))
        }
        _ => false,
    }
}

pub(crate) fn is_bound_method_like(ty: &Type) -> bool {
    match ty {
        Type::BoundMethod(_) => true,
        Type::Overload(_) => true,
        Type::Union(u) => {
            u.members.iter().any(is_bound_method_like)
                && u.members
                    .iter()
                    .all(|ty| ty.is_none() || ty.is_any() || is_bound_method_like(ty))
        }
        _ => false,
    }
}
