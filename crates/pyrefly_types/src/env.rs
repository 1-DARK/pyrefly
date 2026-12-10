/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Access to the definition data that types refer to.

use pyrefly_python::module_key::ModuleKey;
use ruff_python_ast::name::Name;

use crate::class::Class;
use crate::class::ClassDef;
use crate::declaration::DeclarationId;
use crate::declaration::DeclarationRow;
use crate::function::FuncDef;
use crate::function::FuncDefId;
use crate::quantified::TParamDecl;
use crate::sentinel::Sentinel;
use crate::stdlib::Stdlib;
use crate::type_alias::TypeAliasDef;
use crate::type_alias::TypeAliasIndex;
use crate::type_alias::TypeAliasRef;
use crate::type_var::PreInferenceVariance;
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

    /// Expose the raw, untyped body of a monomorphic alias to DAG-aware report consumers.
    /// The body is borrowed and its alias edges are not recursively opened here.
    fn raw_monomorphic_alias_body(&self, _alias: &TypeAliasRef) -> Option<&Type> {
        None
    }

    /// Binding-time data of a declaration: its row in the metadata of the current version of
    /// `module`. An id that the module no longer has, because the module was rebuilt without the
    /// declaration, reads a placeholder row.
    fn declaration(&self, module: ModuleKey, id: DeclarationId) -> &DeclarationRow;

    /// The name of a sentinel, which the first argument of its `Sentinel` call gives, or else the
    /// name of the variable it is assigned to.
    fn sentinel_name(&self, sentinel: &Sentinel) -> &Name;

    /// A class's type parameters, which are empty if the class is not generic.
    fn class_tparams<'a>(&'a self, cls: &'a Class) -> &'a TParams;

    /// The bound or constraints written by a type parameter declaration that writes one.
    fn declared_restriction<'a>(&'a self, decl: &'a TParamDecl) -> &'a Restriction;

    /// The default written by a type parameter declaration that writes one. A legacy
    /// declaration's default names other legacy type variables as declared, not as the type
    /// parameters of any definition (see `TParams::default_in_scope`).
    fn declared_default<'a>(&'a self, decl: &'a TParamDecl) -> Option<&'a Type>;

    /// The variance written by a legacy type variable declaration that writes one.
    fn declared_variance(&self, decl: &TParamDecl) -> PreInferenceVariance;
}
