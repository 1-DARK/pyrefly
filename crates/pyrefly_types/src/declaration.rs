/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use parse_display::Display;
use pyrefly_python::module::Module;
use pyrefly_python::nesting_context::NestingContext;
use pyrefly_python::qname::QName;
use ruff_python_ast::Identifier;
use ruff_python_ast::name::Name;
use ruff_text_size::TextRange;

use crate::def_path::DefId;
use crate::def_path::DefPath;
use crate::equality::TypeEq;
use crate::quantified::QuantifiedKind;
use crate::type_ord::TypeOrd;
use crate::type_var::RestrictionKind;

/// Which declaration of a type variable, `ParamSpec`, `TypeVarTuple` or sentinel in its module a
/// type refers to: a `DefId`, a hash of the declaration's path (see `DefPath`). Only renaming the
/// declaration or a scope that encloses it, or adding or removing an earlier definition with the
/// same name in one of those scopes, changes the id, so an edit elsewhere in the
/// module changes no type, and a type from before the edit can still look up its declaration: the
/// binding phase records the binding facts of each declaration in the module's metadata under its
/// id (`DeclarationRow`), which `TypeEnv::declaration` reads. The id does not order declarations:
/// they order by name, module and path.
#[derive(Debug, Clone, Copy, Dupe, Eq, PartialEq, Hash, PartialOrd, Ord)]
#[derive(Display)]
pub struct DeclarationId(DefId);

impl DeclarationId {
    /// The id of the declaration of `path`, if no earlier declaration of its module has the same
    /// hash (see `disambiguate`).
    pub fn new(path: DefPath) -> Self {
        Self(DefId::new(path))
    }

    /// The id of this declaration given which ids the earlier declarations of its module have
    /// taken (see `DefId::disambiguate`).
    pub fn disambiguate(self, taken: impl Fn(Self) -> bool) -> Self {
        Self(self.0.disambiguate(|id| taken(Self(id))))
    }
}

impl TypeEq for DeclarationId {}
impl TypeOrd for DeclarationId {}

/// The binding facts of a declaration of a type variable, `ParamSpec`, `TypeVarTuple`, PEP 695
/// type parameter or sentinel: its row in its module's metadata, which `TypeEnv::declaration`
/// reads.
#[derive(Debug, Clone)]
pub struct DeclarationRow {
    /// The declared name, its module and its position. A sentinel's declared name is the name of
    /// the variable it is assigned to; the sentinel's own name is a solved fact (see
    /// `TypeEnv::sentinel_name`).
    pub qname: QName,
    /// Which of the definitions with the declared name in its scope the declaration is, in source
    /// order, whatever their kinds. It is part of the declaration's path (see `DefPath`).
    pub path_index: u32,
    pub kind: DeclarationKind,
}

impl DeclarationRow {
    /// The row that a `TypeEnv` returns for a declaration that its module does not have, because
    /// the module was rebuilt without it.
    pub fn placeholder(module: &Module) -> Self {
        Self {
            qname: QName::new(
                Identifier::new(Name::new_static("<placeholder>"), TextRange::default()),
                NestingContext::toplevel(),
                module.dupe(),
            ),
            path_index: 0,
            kind: DeclarationKind::Sentinel,
        }
    }
}

/// What a declaration declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclarationKind {
    /// A type parameter of the given kind, the kind of restriction that the declaration writes,
    /// and whether it writes a default and a variance.
    TypeParameter {
        kind: QuantifiedKind,
        restriction_kind: RestrictionKind,
        has_default: bool,
        has_variance: bool,
    },
    Sentinel,
}

/// Where a declaration is in the current version of its module.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeclarationPosition<'a> {
    pub(crate) module: &'a Module,
    pub(crate) range: TextRange,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ids_depend_on_path() {
        let t = |index| DefPath::top_level().child("T", index);
        let f_t = DefPath::top_level().child("f", 0).child("T", 0);
        assert_ne!(DeclarationId::new(t(0)), DeclarationId::new(t(1)));
        assert_ne!(DeclarationId::new(t(0)), DeclarationId::new(f_t));
    }
}
