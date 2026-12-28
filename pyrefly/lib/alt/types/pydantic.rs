/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_derive::TypeEq;
use pyrefly_derive::VisitMut;
use ruff_python_ast::name::Name;

use crate::binding::pydantic::PydanticAliasGenerator;

/// Options that control whether fields are populated by their names or aliases.
/// `None` means the option was not configured and its Pydantic default applies.
#[derive(Debug, Clone, PartialEq, Eq, TypeEq, Default)]
pub(crate) struct PydanticValidationFlags {
    pub(crate) validate_by_name: Option<bool>,
    pub(crate) validate_by_alias: Option<bool>,
    /// Whether the model validates arbitrary objects by reading their attributes.
    pub(crate) from_attributes: bool,
    /// Model validation configuration was present but could not be interpreted.
    pub(crate) uncertain: bool,
}

impl PydanticValidationFlags {
    pub(crate) fn validate_by_name(&self) -> bool {
        self.validate_by_name.unwrap_or(false)
    }

    pub(crate) fn validate_by_alias(&self) -> bool {
        self.validate_by_alias.unwrap_or(true)
    }

    /// Whether the model may validate arbitrary objects by reading their attributes, including
    /// when its configuration could not be interpreted.
    pub(crate) fn may_validate_from_attributes(&self) -> bool {
        self.from_attributes || self.uncertain
    }
}

/// Configuration for a Pydantic model.
/// For pydantic dataclasses, `frozen`, `extra`, and `strict` are `None` because
/// they come from decorator arguments via dataclass_transform, not from this config.
#[derive(Clone, Debug, TypeEq, PartialEq, Eq, VisitMut, Default)]
pub(crate) struct PydanticConfig {
    pub(crate) frozen: Option<bool>,
    pub(crate) validation_flags: PydanticValidationFlags,
    pub(crate) validation_alias_generator: Option<PydanticAliasGenerator>,
    pub(crate) extra: Option<bool>,
    pub(crate) strict: Option<bool>,
    pub(crate) pydantic_model_kind: PydanticModelKind,
}

#[derive(Clone, Debug, TypeEq, PartialEq, Eq, VisitMut, Default)]
pub(crate) enum PydanticModelKind {
    #[default]
    BaseModel,
    RootModel,
    BaseSettings,
    /// A class decorated with `@pydantic.dataclasses.dataclass`.
    DataClass,
}

impl PydanticModelKind {
    /// Whether Pydantic excludes `name` from the class's fields. A model treats every name with a
    /// leading underscore, including dunder names, as a private attribute or plain class
    /// attribute, so it is neither a field nor frozen. A Pydantic dataclass follows the standard
    /// dataclass rules, which have no such exclusion.
    pub(crate) fn excludes_field_name(&self, name: &Name) -> bool {
        *self != Self::DataClass && name.starts_with('_')
    }
}
