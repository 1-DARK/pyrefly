/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_derive::TypeEq;
use pyrefly_derive::VisitMut;
use ruff_python_ast::name::Name;
use starlark_map::small_set::SmallSet;

use crate::binding::pydantic::PydanticAliasGenerator;
use crate::binding::pydantic::PydanticConfigDict;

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

/// Configuration for a Pydantic model or dataclass. `None` for `frozen`, `extra` or `strict` keeps
/// the value from the dataclass keywords.
#[derive(Clone, Debug)]
pub(crate) struct PydanticConfig {
    pub(crate) frozen: Option<bool>,
    pub(crate) validation_flags: PydanticValidationFlags,
    pub(crate) validation_alias_generator: Option<PydanticAliasGenerator>,
    pub(crate) extra: Option<bool>,
    pub(crate) strict: Option<bool>,
    pub(crate) kind: PydanticClassKind,
}

#[derive(Clone, Debug)]
pub(crate) enum PydanticClassKind {
    Model(PydanticModelKind),
    /// A dataclass, with the config that it reads.
    Dataclass(PydanticConfigDict),
}

/// The Pydantic data that the dataclass metadata of a Pydantic model or dataclass carries.
#[derive(Clone, Debug, TypeEq, PartialEq, Eq)]
pub(crate) struct PydanticMetadata {
    pub(crate) validation_flags: PydanticValidationFlags,
    pub(crate) alias_generator: Option<PydanticAliasGenerator>,
    /// Fields targeted by `@field_validator(mode='before'|'plain')`, including inherited.
    pub(crate) before_validator_fields: SmallSet<Name>,
}

#[derive(Clone, Copy, Debug, TypeEq, PartialEq, Eq, VisitMut)]
pub(crate) enum PydanticModelKind {
    BaseModel,
    RootModel,
    BaseSettings,
}
