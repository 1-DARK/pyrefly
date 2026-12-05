/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Access to the definition data that types refer to.

use pyrefly_python::module_key::ModuleKey;

use crate::class::Class;
use crate::class::ClassDef;
use crate::declaration::DeclarationId;
use crate::declaration::DeclarationPosition;
use crate::function::FuncDef;
use crate::function::FuncDefId;
use crate::quantified::Quantified;
use crate::quantified::TParamDecl;
use crate::stdlib::Stdlib;
use crate::type_alias::TypeAliasDef;
use crate::type_alias::TypeAliasIndex;
use crate::type_var::Restriction;
use crate::types::TParams;
use crate::types::Type;

/// Read access to definition data that `Type` refers to but does not contain.
/// Every context that holds types can provide one: the solver, a transaction
/// after solving, and tests. Returned borrows live as long as both the env
/// borrow and the argument borrow, so the same signatures work whether the data
/// is stored in the type or in a table owned by the env.
pub trait TypeEnv {
    fn stdlib(&self) -> &Stdlib;

    /// Binding-time data of a class definition: the class's row in its module's metadata. Every
    /// read of a class within one env returns the same row. An id that the class's module no longer
    /// has, because the module was rebuilt without the class, reads a placeholder row.
    fn class_def<'a>(&'a self, cls: &'a Class) -> &'a ClassDef;

    /// Binding-time data of a function definition: the function's row in its module's metadata.
    /// An id that the function's module no longer has, because the module was rebuilt without the
    /// function, reads a placeholder row.
    fn func_def<'a>(&'a self, id: &'a FuncDefId) -> &'a FuncDef;

    /// Binding-time data of the type alias with id `index` in `module`: its row in the module's
    /// metadata. An id that the module no longer has, because the module was rebuilt without the
    /// alias, reads a placeholder row.
    fn type_alias_def(&self, module: ModuleKey, index: TypeAliasIndex) -> &TypeAliasDef;

    /// Where the current version of `module` has its declaration at `declaration` (see
    /// `DeclarationId`), or `None` if the module was rebuilt without it.
    fn declaration_position(
        &self,
        module: ModuleKey,
        declaration: DeclarationId,
    ) -> Option<DeclarationPosition<'_>>;

    /// A class's type parameters, which are empty if the class is not generic.
    fn class_tparams<'a>(&'a self, cls: &'a Class) -> &'a TParams;

    /// A type variable's bound or constraints. The default reads the restriction stored in the
    /// `Quantified` itself.
    fn type_var_restriction<'a>(&'a self, q: &'a Quantified) -> &'a Restriction {
        q.inline_restriction()
    }

    /// A type variable's default. The default reads the default stored in the `Quantified`
    /// itself.
    fn type_var_default<'a>(&'a self, q: &'a Quantified) -> Option<&'a Type> {
        q.inline_default()
    }

    /// The bound or constraints written by a type parameter declaration that writes one.
    fn declared_restriction<'a>(&'a self, decl: &'a TParamDecl) -> &'a Restriction;

    /// The default written by a type parameter declaration that writes one. A legacy
    /// declaration's default names other legacy type variables as declared, not as the type
    /// parameters of any definition (see `TParams::default_in_scope`).
    fn declared_default<'a>(&'a self, decl: &'a TParamDecl) -> Option<&'a Type>;
}
