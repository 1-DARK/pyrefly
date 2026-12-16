/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Metadata collected during the binding phase that can be queried
//! without going through the solve/calculation code paths.
//!
//! This module stores per-class metadata (the class definition and its fields),
//! found by `ClassDefId`, per-function metadata, found by `FuncDefIndex`, and the positions of the
//! declarations of type variables and sentinels, found by `DeclarationId`.

use dupe::Dupe;
use pyrefly_python::module::Module;
use pyrefly_python::nesting_context::NestingContext;
use pyrefly_python::qname::QName;
use pyrefly_types::class::ClassDef;
use pyrefly_types::class::ClassDefId;
use pyrefly_types::class::ClassFields;
use pyrefly_types::declaration::DeclarationId;
use pyrefly_types::declaration::DeclarationRow;
use pyrefly_types::function::FuncDef;
use pyrefly_types::function::FuncDefIndex;
use pyrefly_types::type_alias::TypeAliasDef;
use pyrefly_types::type_alias::TypeAliasIndex;
use ruff_python_ast::Identifier;
use ruff_python_ast::name::Name;
use ruff_text_size::TextRange;

use crate::binding::def_rows::DefRows;

/// Metadata for a single class definition, populated during binding.
#[derive(Debug, Clone)]
pub(crate) struct ClassMetadata {
    /// The definition data of the class, which a `TypeEnv` reads for a `Class` of this module.
    pub(crate) def: ClassDef,
    /// The fields are all the names declared on the class that we were able to detect
    /// from an AST traversal, which includes:
    /// - any name defined in the class body (e.g. by assignment or a def statement)
    /// - attributes annotated in the class body (but not necessarily defined)
    /// - anything assigned to something we think is a `self` or `cls` argument
    ///
    /// The last case may include names that are actually declared in a parent class,
    /// because at binding time we cannot know that so we have to treat assignment
    /// as potentially defining a field that would not otherwise exist.
    pub(crate) fields: ClassFields,
}

impl ClassMetadata {
    fn placeholder(module: &Module) -> Self {
        Self {
            def: ClassDef::new(
                QName::new(
                    Identifier::new(Name::new_static("<placeholder>"), TextRange::default()),
                    NestingContext::toplevel(),
                    module.dupe(),
                ),
                0,
                false,
                false,
                None,
                false,
                false,
            ),
            fields: ClassFields::empty(),
        }
    }
}

/// What differs between two versions of a class's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClassRowChange {
    /// The fields that the class declares.
    pub(crate) fields: bool,
    /// The class's definition facts (see `ClassDef::same_definition`).
    pub(crate) def: bool,
}

/// Metadata collected during the binding phase for all classes, functions and declarations of type
/// variables and sentinels in a module.
///
/// Stored in an `Arc` so it can be shared between `Answers` and `Solutions`
/// without copying. During access, callers hold a `Guard` or
/// borrow through the `Arc` rather than cloning it, avoiding contended
/// atomic reference count operations.
#[derive(Debug, Clone)]
pub(crate) struct BindingsMetadata {
    /// The row of each class.
    classes: DefRows<ClassDefId, ClassMetadata>,
    /// The row of each declaration of a type variable, `ParamSpec`, `TypeVarTuple`, PEP 695 type
    /// parameter or sentinel.
    declarations: DefRows<DeclarationId, DeclarationRow>,
    /// The row that `get_declaration_or_placeholder` returns for an id that the module does not
    /// have.
    declaration_placeholder: DeclarationRow,
    /// The row of a class that has an id but whose definition is not bound yet, and the row that
    /// `get_class_or_placeholder` returns for an id that the module does not have. The binding of
    /// every class definition replaces its row, so no row is a placeholder once the module is
    /// bound.
    placeholder: ClassMetadata,
    /// The row of each function.
    functions: DefRows<FuncDefIndex, FuncDef>,
    /// The row that `get_function_or_placeholder` returns for an id that the module does not have.
    function_placeholder: FuncDef,
    /// The row of each type alias.
    type_aliases: DefRows<TypeAliasIndex, TypeAliasDef>,
    /// The row that `get_type_alias_or_placeholder` returns for an id that the module does not
    /// have.
    type_alias_placeholder: TypeAliasDef,
}

impl BindingsMetadata {
    pub(crate) fn new(module: &Module) -> Self {
        Self {
            classes: DefRows::new(),
            declarations: DefRows::new(),
            declaration_placeholder: DeclarationRow::placeholder(module),
            placeholder: ClassMetadata::placeholder(module),
            functions: DefRows::new(),
            function_placeholder: FuncDef::placeholder(module),
            type_aliases: DefRows::new(),
            type_alias_placeholder: TypeAliasDef::placeholder(module),
        }
    }

    /// Record a class under `id`, told apart from the earlier classes with the same id (see
    /// `ClassDefId::disambiguate`), with a placeholder row that the binding of the class definition
    /// replaces, and return the id it is recorded under.
    pub(crate) fn push_class(&mut self, id: ClassDefId) -> ClassDefId {
        let id = id.disambiguate(|id| self.classes.position(id).is_some());
        self.classes.push(id, self.placeholder.clone());
        id
    }

    /// Record the declaration `row` under `id`, told apart from the earlier declarations with the
    /// same id (see `DeclarationId::disambiguate`), and return the id it is recorded under.
    pub(crate) fn push_declaration(
        &mut self,
        id: DeclarationId,
        row: DeclarationRow,
    ) -> DeclarationId {
        let id = id.disambiguate(|id| self.declarations.position(id).is_some());
        self.declarations.push(id, row);
        id
    }

    /// The row of the declaration with `id`, or the module's placeholder row if the module does
    /// not have it, because the module was rebuilt without it during this epoch.
    pub(crate) fn get_declaration_or_placeholder(&self, id: DeclarationId) -> &DeclarationRow {
        self.declarations
            .get(id)
            .unwrap_or(&self.declaration_placeholder)
    }

    pub(crate) fn get_class(&self, id: ClassDefId) -> &ClassMetadata {
        self.get_class_checked(id)
            .expect("the binding records every class of its module")
    }

    /// The row of the class with `id`, or `None` if the module does not have it, because the id
    /// is stale after an incremental rebuild.
    pub(crate) fn get_class_checked(&self, id: ClassDefId) -> Option<&ClassMetadata> {
        self.classes.get(id)
    }

    /// The row of the class with `id`, or the module's placeholder row if the module does not have
    /// it. A class from another module is missing if that module was rebuilt without it during
    /// this epoch. A reader of the placeholder has recorded a dependency on the class, and the
    /// rebuilt module reports the missing row as changed (see `changed_class_rows`), so the reader
    /// is recomputed in the next epoch.
    pub(crate) fn get_class_or_placeholder(&self, id: ClassDefId) -> &ClassMetadata {
        self.get_class_checked(id).unwrap_or(&self.placeholder)
    }

    pub(crate) fn get_class_mut(&mut self, id: ClassDefId) -> &mut ClassMetadata {
        self.classes
            .get_mut(id)
            .expect("the binding records every class of its module")
    }

    /// The position of the class with `id` among the classes of the module, in source order.
    pub(crate) fn class_position(&self, id: ClassDefId) -> Option<usize> {
        self.classes.position(id)
    }

    /// Record the function `def` under `id`, told apart from the earlier functions with the same
    /// id (see `FuncDefIndex::disambiguate`), and return the id it is recorded under.
    pub(crate) fn push_function(&mut self, id: FuncDefIndex, def: FuncDef) -> FuncDefIndex {
        let id = id.disambiguate(|id| self.functions.position(id).is_some());
        self.functions.push(id, def);
        id
    }

    /// The row of the function with `id`, or `None` if the module does not have it, because the id
    /// is stale after an incremental rebuild.
    pub(crate) fn get_function_checked(&self, id: FuncDefIndex) -> Option<&FuncDef> {
        self.functions.get(id)
    }

    /// The row of the function with `id`, or the module's placeholder row if the module does not
    /// have it, because the module was rebuilt without it during this epoch.
    pub(crate) fn get_function_or_placeholder(&self, id: FuncDefIndex) -> &FuncDef {
        self.get_function_checked(id)
            .unwrap_or(&self.function_placeholder)
    }

    /// The position of the function with `id` among the functions of the module, in source order.
    pub(crate) fn function_position(&self, id: FuncDefIndex) -> Option<usize> {
        self.functions.position(id)
    }

    /// The ids and rows of the functions of the module, in no particular order.
    pub(crate) fn functions(&self) -> impl Iterator<Item = (&FuncDefIndex, &FuncDef)> {
        self.functions.iter()
    }

    /// Record the type alias `def` under `id`, told apart from the earlier type aliases with the
    /// same id (see `TypeAliasIndex::disambiguate`), and return the id it is recorded under.
    pub(crate) fn push_type_alias(
        &mut self,
        id: TypeAliasIndex,
        def: TypeAliasDef,
    ) -> TypeAliasIndex {
        let id = id.disambiguate(|id| self.type_aliases.position(id).is_some());
        self.type_aliases.push(id, def);
        id
    }

    /// The row of the type alias with `id`, or the module's placeholder row if the module does not
    /// have it, because the module was rebuilt without it during this epoch.
    pub(crate) fn get_type_alias_or_placeholder(&self, id: TypeAliasIndex) -> &TypeAliasDef {
        self.type_aliases
            .get(id)
            .unwrap_or(&self.type_alias_placeholder)
    }

    /// Release the spare capacity of the rows once the module is bound.
    pub(crate) fn finish(&mut self) {
        self.classes.shrink_to_fit();
        self.functions.shrink_to_fit();
        self.type_aliases.shrink_to_fit();
        self.declarations.shrink_to_fit();
    }

    pub(crate) fn get_function_mut(&mut self, id: FuncDefIndex) -> &mut FuncDef {
        self.functions
            .get_mut(id)
            .expect("the binding records every function of its module")
    }

    /// The classes whose rows differ between `self` and `other`, and what differs. Rows are
    /// compared by id, wherever in the file their classes are, so moving a class changes nothing.
    /// A class that only one of them has counts as a change to both its fields and its definition.
    pub(crate) fn changed_class_rows<'a>(
        &'a self,
        other: &'a Self,
    ) -> impl Iterator<Item = (ClassDefId, ClassRowChange)> + 'a {
        let changed = self.classes.iter().filter_map(|(id, x)| {
            let change = match other.get_class_checked(*id) {
                Some(y) => ClassRowChange {
                    fields: !x.fields.same_declarations(&y.fields),
                    def: !x.def.same_definition(&y.def),
                },
                None => ClassRowChange {
                    fields: true,
                    def: true,
                },
            };
            (change.fields || change.def).then_some((*id, change))
        });
        let only_in_other = other
            .classes
            .iter()
            .map(|(id, _)| id)
            .filter(|id| self.class_position(**id).is_none())
            .map(|id| {
                (
                    *id,
                    ClassRowChange {
                        fields: true,
                        def: true,
                    },
                )
            });
        changed.chain(only_in_other)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use pyrefly_python::module_name::ModuleName;
    use pyrefly_python::module_path::ModulePath;
    use pyrefly_types::def_path::DefPath;
    use starlark_map::small_set::SmallSet;

    use super::*;
    use crate::binding::binding::KeyExport;
    use crate::test::util::mk_state;

    /// Classes recorded under one id get distinct ids, and every class is found under its own id,
    /// including after the table grows.
    #[test]
    fn test_classes_with_one_id_are_told_apart() {
        let module = Module::new(
            ModuleName::from_str("foo"),
            ModulePath::memory(PathBuf::from("foo.py")),
            Arc::new(String::new()),
        );
        let mut metadata = BindingsMetadata::new(&module);
        let same = ClassDefId::new(DefPath::top_level().child("C", 0));
        let ids = (0..20)
            .map(|i| {
                if i % 2 == 0 {
                    metadata.push_class(same)
                } else {
                    metadata.push_class(ClassDefId::new(DefPath::top_level().child("D", i)))
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(ids[0], same);
        assert_eq!(
            ids.iter().collect::<SmallSet<_>>().len(),
            ids.len(),
            "ids should be distinct"
        );
        for (position, id) in ids.iter().enumerate() {
            assert_eq!(metadata.class_position(*id), Some(position));
        }
        assert_eq!(
            metadata.class_position(ClassDefId::new(DefPath::top_level().child("E", 0))),
            None
        );
    }

    /// A function's row names the class whose body defines it: a method has one, a function nested
    /// in a method has none, and a method of a class defined in a function has that class.
    #[test]
    fn test_function_rows_name_their_defining_class() {
        let (handle, state) = mk_state(
            r#"
class A:
    def m(self):
        def inner(): ...
        return inner
def outer():
    class B:
        def n(self): ...
    return B
x = A.m
y = A().m()
z = outer().n
"#,
        );
        let transaction = state.transaction();
        let env = transaction.type_env(&handle);
        let solutions = transaction.get_solutions(&handle).unwrap();
        let class_name = |name: &str| {
            let ty = solutions.get(&KeyExport(Name::new(name)));
            let metadata = ty.toplevel_func_metadata().expect("a function");
            metadata
                .kind
                .class(&env)
                .map(|cls| cls.name(&env).to_string())
        };
        assert_eq!(class_name("x").as_deref(), Some("A"));
        assert_eq!(class_name("y"), None);
        assert_eq!(class_name("z").as_deref(), Some("B"));
    }
}
