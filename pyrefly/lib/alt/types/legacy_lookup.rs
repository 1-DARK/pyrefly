/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fmt;

use pyrefly_derive::TypeEq;
use pyrefly_derive::Visit;
use pyrefly_derive::VisitMut;
use pyrefly_types::env::TypeEnv;
use pyrefly_types::quantified::Quantified;
use pyrefly_util::display::DisplayWith;
use ruff_python_ast::name::Name;

/// Python's legacy (pre-PEP 695) type variable syntax is not syntactic at all, it requires
/// name resolution of global variables plus multiple sets of rules for when a global that
/// is a type variable placeholder is allowed to be used as a type parameter.
///
/// This type represents the result of such a lookup for one definition: the type variables
/// that its signature, bases or value declares as its type parameters, each as a `Quantified`.
#[derive(
    Debug, Clone, Visit, VisitMut, TypeEq, PartialEq, Eq, PartialOrd, Ord, Hash, Default
)]
pub(crate) struct LegacyTypeParams {
    /// The type parameters, in the order their type variables first appear.
    tparams: Box<[LegacyTypeParam]>,
    /// For a function, how many of the type parameters its parameters declare. They come first.
    in_parameters: usize,
}

/// A legacy type parameter of a definition.
#[derive(
    Debug, Clone, Visit, VisitMut, TypeEq, PartialEq, Eq, PartialOrd, Ord, Hash
)]
pub(crate) struct LegacyTypeParam {
    pub(crate) quantified: Quantified,
    /// The names that the definition reads the type variable by, other than attributes
    /// (`foo.T`). A PEP 695 type parameter of one of these names in the body shadows it.
    pub(crate) names: Vec<Name>,
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for LegacyTypeParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, _: &(dyn TypeEnv + 'e)) -> fmt::Result {
        write!(
            f,
            "[{}]",
            self.tparams
                .iter()
                .map(|p| p.quantified.name().as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

impl LegacyTypeParams {
    pub(crate) fn new(tparams: Vec<LegacyTypeParam>, in_parameters: usize) -> Self {
        Self {
            tparams: tparams.into_boxed_slice(),
            in_parameters,
        }
    }

    /// All of the type parameters.
    pub(crate) fn all(&self) -> &[LegacyTypeParam] {
        &self.tparams
    }

    /// The type parameters that a function's parameters declare.
    pub(crate) fn in_parameters(&self) -> &[LegacyTypeParam] {
        &self.tparams[..self.in_parameters]
    }

    pub(crate) fn quantifieds(&self) -> impl Iterator<Item = &Quantified> {
        self.tparams.iter().map(|p| &p.quantified)
    }
}
