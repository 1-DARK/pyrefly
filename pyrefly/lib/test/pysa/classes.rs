/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;
use std::fs;

use dupe::Dupe;
use pretty_assertions::assert_eq;
use pyrefly_config::config::ConfigFile;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use pyrefly_types::class::ClassType;
use pyrefly_types::types::Type;
use pyrefly_util::thread_pool::TEST_THREAD_COUNT;
use tempfile::TempDir;

use crate::binding::binding::KeyClass;
use crate::commands::config_finder::default_config_finder;
use crate::lsp::non_wasm::module_helpers::handle_from_module_path;
use crate::report::pysa::call_graph::Target;
use crate::report::pysa::class::ClassDefinition;
use crate::report::pysa::class::ClassId;
use crate::report::pysa::class::PysaClassField;
use crate::report::pysa::class::PysaClassFieldDeclaration;
use crate::report::pysa::class::PysaClassMro;
use crate::report::pysa::class::export_all_classes;
use crate::report::pysa::context::ModuleAnswersContext;
use crate::report::pysa::context::ModuleContext;
use crate::report::pysa::context::PysaResolver;
use crate::report::pysa::function::FuncDefPosition;
use crate::report::pysa::location::PysaLocation;
use crate::report::pysa::module::ModuleIds;
use crate::report::pysa::scope::ScopeParent;
use crate::report::pysa::types::PysaType;
use crate::state::require::Require;
use crate::state::state::State;
use crate::test::pysa::utils::create_location;
use crate::test::pysa::utils::create_state;
use crate::test::pysa::utils::get_class;
use crate::test::pysa::utils::get_class_ref;
use crate::test::pysa::utils::get_function_ref;
use crate::test::pysa::utils::get_handle_for_module_name;

fn typed_dict_keys_field(context: &ModuleContext) -> PysaClassField {
    PysaClassField {
        type_: PysaType::from_type(
            &context.answers_context.answers.heap().mk_class_type(
                context.answers_context.stdlib.frozenset(
                    context
                        .answers_context
                        .answers
                        .heap()
                        .mk_class_type(context.answers_context.stdlib.str().clone()),
                ),
            ),
            context,
        ),
        explicit_annotation: None,
        location: None,
        declaration_kind: None,
    }
}

fn create_simple_class(
    name: &str,
    id: u32,
    parent: ScopeParent,
    name_location: PysaLocation,
) -> ClassDefinition {
    ClassDefinition {
        class_id: ClassId::from_int(id),
        name: name.to_owned(),
        name_location,
        bases: Vec::new(),
        mro: PysaClassMro::Resolved(Vec::new()),
        parent,
        is_synthesized: false,
        is_dataclass: false,
        is_named_tuple: false,
        is_typed_dict: false,
        fields: HashMap::new(),
        decorator_callees: HashMap::new(),
    }
}

fn test_exported_classes(
    module_name: &str,
    python_code: &str,
    create_expected_class_definitions: &dyn Fn(&ModuleContext) -> Vec<ClassDefinition>,
) {
    let state = create_state(module_name, python_code);
    let transaction = state.transaction();
    let handles = transaction.handles();
    let module_ids = ModuleIds::new(&handles);

    let test_module_handle = get_handle_for_module_name(module_name, &transaction);
    let resolver = PysaResolver::new_for_test(
        &transaction,
        &module_ids,
        test_module_handle.dupe(),
        &handles,
    );
    let context = ModuleContext {
        answers_context: ModuleAnswersContext::create(
            test_module_handle.dupe(),
            &transaction,
            &module_ids,
        ),
        resolver: &resolver,
    };

    let expected_class_definitions = create_expected_class_definitions(&context);

    let actual_class_definitions = export_all_classes(&context);

    // Sort definitions by class id.
    let mut actual_class_definitions = actual_class_definitions.into_iter().collect::<Vec<_>>();
    actual_class_definitions.sort_by_key(|(class_id, _)| *class_id);
    let actual_class_definitions = actual_class_definitions
        .into_iter()
        .map(|(_, class_definition)| class_definition)
        .collect::<Vec<_>>();

    assert_eq!(expected_class_definitions, actual_class_definitions);
}

#[macro_export]
macro_rules! exported_classes_testcase {
    ($name:ident, $code:literal, $expected:expr,) => {
        #[test]
        fn $name() {
            $crate::test::pysa::classes::test_exported_classes("test", $code, $expected);
        }
    };
}

#[macro_export]
macro_rules! exported_class_testcase {
    ($name:ident, $code:literal, $expected:expr,) => {
        #[test]
        fn $name() {
            let expected_closure = $expected;
            $crate::test::pysa::classes::test_exported_classes(
                "test",
                $code,
                &|context: &ModuleContext| vec![expected_closure(context)],
            );
        }
    };
}

exported_class_testcase!(
    test_export_simple_class,
    r#"
class Foo:
    pass
"#,
    &|_context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(2, 7, 2, 10),
        )
    },
);

exported_classes_testcase!(
    test_export_simple_derived_class,
    r#"
class Foo:
    pass
class Bar(Foo):
    pass
"#,
    &|context: &ModuleContext| {
        vec![
            create_simple_class(
                "Foo",
                0,
                ScopeParent::TopLevel,
                create_location(2, 7, 2, 10),
            ),
            create_simple_class(
                "Bar",
                1,
                ScopeParent::TopLevel,
                create_location(4, 7, 4, 10),
            )
            .with_bases(vec![get_class_ref("test", "Foo", context)])
            .with_mro(PysaClassMro::Resolved(vec![get_class_ref(
                "test", "Foo", context,
            )])),
        ]
    },
);

exported_classes_testcase!(
    test_export_multiple_inheritance,
    r#"
class A:
    pass
class B:
    pass
class C(A, B):
    pass
"#,
    &|context: &ModuleContext| {
        vec![
            create_simple_class("A", 0, ScopeParent::TopLevel, create_location(2, 7, 2, 8)),
            create_simple_class("B", 1, ScopeParent::TopLevel, create_location(4, 7, 4, 8)),
            create_simple_class("C", 2, ScopeParent::TopLevel, create_location(6, 7, 6, 8))
                .with_bases(vec![
                    get_class_ref("test", "A", context),
                    get_class_ref("test", "B", context),
                ])
                .with_mro(PysaClassMro::Resolved(vec![
                    get_class_ref("test", "A", context),
                    get_class_ref("test", "B", context),
                ])),
        ]
    },
);

exported_classes_testcase!(
    test_export_diamond_inheritance,
    r#"
class A:
    pass
class B(A):
    pass
class C(A):
    pass
class D(B, C):
    pass
"#,
    &|context: &ModuleContext| {
        vec![
            create_simple_class("A", 0, ScopeParent::TopLevel, create_location(2, 7, 2, 8)),
            create_simple_class("B", 1, ScopeParent::TopLevel, create_location(4, 7, 4, 8))
                .with_bases(vec![get_class_ref("test", "A", context)])
                .with_mro(PysaClassMro::Resolved(vec![get_class_ref(
                    "test", "A", context,
                )])),
            create_simple_class("C", 2, ScopeParent::TopLevel, create_location(6, 7, 6, 8))
                .with_bases(vec![get_class_ref("test", "A", context)])
                .with_mro(PysaClassMro::Resolved(vec![get_class_ref(
                    "test", "A", context,
                )])),
            create_simple_class("D", 3, ScopeParent::TopLevel, create_location(8, 7, 8, 8))
                .with_bases(vec![
                    get_class_ref("test", "B", context),
                    get_class_ref("test", "C", context),
                ])
                .with_mro(PysaClassMro::Resolved(vec![
                    get_class_ref("test", "B", context),
                    get_class_ref("test", "C", context),
                    get_class_ref("test", "A", context),
                ])),
        ]
    },
);

exported_classes_testcase!(
    test_export_nested_classes,
    r#"
class Foo:
    class Bar:
        pass
"#,
    &|context: &ModuleContext| {
        vec![
            create_simple_class(
                "Foo",
                0,
                ScopeParent::TopLevel,
                create_location(2, 7, 2, 10),
            )
            .with_fields(HashMap::from([(
                "Bar".into(),
                PysaClassField {
                    type_: PysaType::from_type(
                        &context.answers_context.answers.heap().mk_type_of(
                            context
                                .answers_context
                                .answers
                                .heap()
                                .mk_class_type(ClassType::new(
                                    get_class("test", "Bar", context),
                                    Default::default(),
                                )),
                        ),
                        context,
                    ),
                    explicit_annotation: None,
                    location: Some(create_location(3, 11, 3, 14)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DefinedWithoutAssign),
                },
            )])),
            create_simple_class(
                "Bar",
                1,
                ScopeParent::Class {
                    class_id: ClassId::from_int(0),
                },
                create_location(3, 11, 3, 14),
            ),
        ]
    },
);

exported_class_testcase!(
    test_export_class_nested_in_function,
    r#"
def foo():
    class Foo:
        pass
    return Foo
"#,
    &|_context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::Function {
                func_def_index: FuncDefPosition(0),
            },
            create_location(3, 11, 3, 14),
        )
    },
);

exported_class_testcase!(
    test_export_namedtuple_class,
    r#"
from collections import namedtuple
Point = namedtuple('Point', ['x', 'y'])
"#,
    &|context: &ModuleContext| {
        ClassDefinition {
            class_id: ClassId::from_int(0),
            name: "Point".to_owned(),
            name_location: create_location(3, 1, 3, 6),
            bases: vec![get_class_ref(
                "_typeshed._type_checker_internals",
                "NamedTupleFallback",
                context,
            )],
            mro: PysaClassMro::Resolved(vec![
                get_class_ref(
                    "_typeshed._type_checker_internals",
                    "NamedTupleFallback",
                    context,
                ),
                get_class_ref("builtins", "tuple", context),
                get_class_ref("typing", "Sequence", context),
                get_class_ref("typing", "Reversible", context),
                get_class_ref("typing", "Collection", context),
                get_class_ref("typing", "Iterable", context),
                get_class_ref("typing", "Container", context),
            ]),
            parent: ScopeParent::TopLevel,
            is_synthesized: true,
            is_dataclass: false,
            is_named_tuple: true,
            is_typed_dict: false,
            fields: HashMap::from([
                (
                    "x".into(),
                    PysaClassField {
                        type_: PysaType::any_implicit(),
                        explicit_annotation: None,
                        location: Some(create_location(3, 30, 3, 33)),
                        declaration_kind: Some(
                            PysaClassFieldDeclaration::DeclaredWithoutAnnotation,
                        ),
                    },
                ),
                (
                    "y".into(),
                    PysaClassField {
                        type_: PysaType::any_implicit(),
                        explicit_annotation: None,
                        location: Some(create_location(3, 35, 3, 38)),
                        declaration_kind: Some(
                            PysaClassFieldDeclaration::DeclaredWithoutAnnotation,
                        ),
                    },
                ),
                (
                    "__match_args__".into(),
                    PysaClassField {
                        type_: PysaType::from_type(
                            &Type::concrete_tuple(vec![
                                context
                                    .answers_context
                                    .answers
                                    .heap()
                                    .mk_class_type(context.answers_context.stdlib.str().clone()),
                                context
                                    .answers_context
                                    .answers
                                    .heap()
                                    .mk_class_type(context.answers_context.stdlib.str().clone()),
                            ]),
                            context,
                        ),
                        explicit_annotation: None,
                        location: None,
                        declaration_kind: None,
                    },
                ),
            ]),
            decorator_callees: HashMap::new(),
        }
    },
);

exported_class_testcase!(
    test_export_typed_dict,
    r#"
from typing import TypedDict
class Point(TypedDict):
    x: int
    y: int
"#,
    &|context: &ModuleContext| {
        ClassDefinition {
            class_id: ClassId::from_int(0),
            name: "Point".to_owned(),
            name_location: create_location(3, 7, 3, 12),
            bases: vec![get_class_ref(
                "_typeshed._type_checker_internals",
                "TypedDictFallback",
                context,
            )],
            mro: PysaClassMro::Resolved(vec![
                get_class_ref(
                    "_typeshed._type_checker_internals",
                    "TypedDictFallback",
                    context,
                ),
                get_class_ref("typing", "Mapping", context),
                get_class_ref("typing", "Collection", context),
                get_class_ref("typing", "Iterable", context),
                get_class_ref("typing", "Container", context),
            ]),
            parent: ScopeParent::TopLevel,
            is_synthesized: false,
            is_dataclass: false,
            is_named_tuple: false,
            is_typed_dict: true,
            fields: HashMap::from([
                (
                    "x".into(),
                    PysaClassField {
                        type_: PysaType::from_class_type(
                            context.answers_context.stdlib.int(),
                            context,
                        ),
                        explicit_annotation: Some("int".to_owned()),
                        location: Some(create_location(4, 5, 4, 6)),
                        declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                    },
                ),
                (
                    "y".into(),
                    PysaClassField {
                        type_: PysaType::from_class_type(
                            context.answers_context.stdlib.int(),
                            context,
                        ),
                        explicit_annotation: Some("int".to_owned()),
                        location: Some(create_location(5, 5, 5, 6)),
                        declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                    },
                ),
                ("__required_keys__".into(), typed_dict_keys_field(context)),
                ("__optional_keys__".into(), typed_dict_keys_field(context)),
            ]),
            decorator_callees: HashMap::new(),
        }
    },
);

exported_class_testcase!(
    test_export_non_total_typed_dict,
    r#"
from typing import TypedDict
class Point(TypedDict, total=False):
    x: int
    y: int
"#,
    &|context: &ModuleContext| {
        ClassDefinition {
            class_id: ClassId::from_int(0),
            name: "Point".to_owned(),
            name_location: create_location(3, 7, 3, 12),
            bases: vec![get_class_ref(
                "_typeshed._type_checker_internals",
                "TypedDictFallback",
                context,
            )],
            mro: PysaClassMro::Resolved(vec![
                get_class_ref(
                    "_typeshed._type_checker_internals",
                    "TypedDictFallback",
                    context,
                ),
                get_class_ref("typing", "Mapping", context),
                get_class_ref("typing", "Collection", context),
                get_class_ref("typing", "Iterable", context),
                get_class_ref("typing", "Container", context),
            ]),
            parent: ScopeParent::TopLevel,
            is_synthesized: false,
            is_dataclass: false,
            is_named_tuple: false,
            is_typed_dict: true,
            fields: HashMap::from([
                (
                    "x".into(),
                    PysaClassField {
                        type_: PysaType::from_class_type(
                            context.answers_context.stdlib.int(),
                            context,
                        ),
                        explicit_annotation: Some("int".to_owned()),
                        location: Some(create_location(4, 5, 4, 6)),
                        declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                    },
                ),
                (
                    "y".into(),
                    PysaClassField {
                        type_: PysaType::from_class_type(
                            context.answers_context.stdlib.int(),
                            context,
                        ),
                        explicit_annotation: Some("int".to_owned()),
                        location: Some(create_location(5, 5, 5, 6)),
                        declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                    },
                ),
                ("__required_keys__".into(), typed_dict_keys_field(context)),
                ("__optional_keys__".into(), typed_dict_keys_field(context)),
            ]),
            decorator_callees: HashMap::new(),
        }
    },
);

exported_class_testcase!(
    test_export_typing_namedtuple_class,
    r#"
import typing
class Foo(typing.NamedTuple):
    x: int
    y: str
"#,
    &|context: &ModuleContext| {
        ClassDefinition {
            class_id: ClassId::from_int(0),
            name: "Foo".to_owned(),
            name_location: create_location(3, 7, 3, 10),
            bases: vec![get_class_ref(
                "_typeshed._type_checker_internals",
                "NamedTupleFallback",
                context,
            )],
            mro: PysaClassMro::Resolved(vec![
                get_class_ref(
                    "_typeshed._type_checker_internals",
                    "NamedTupleFallback",
                    context,
                ),
                get_class_ref("builtins", "tuple", context),
                get_class_ref("typing", "Sequence", context),
                get_class_ref("typing", "Reversible", context),
                get_class_ref("typing", "Collection", context),
                get_class_ref("typing", "Iterable", context),
                get_class_ref("typing", "Container", context),
            ]),
            parent: ScopeParent::TopLevel,
            is_synthesized: false,
            is_dataclass: false,
            is_named_tuple: true,
            is_typed_dict: false,
            fields: HashMap::from([
                (
                    "x".into(),
                    PysaClassField {
                        type_: PysaType::from_class_type(
                            context.answers_context.stdlib.int(),
                            context,
                        ),
                        explicit_annotation: Some("int".into()),
                        location: Some(create_location(4, 5, 4, 6)),
                        declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                    },
                ),
                (
                    "y".into(),
                    PysaClassField {
                        type_: PysaType::from_class_type(
                            context.answers_context.stdlib.str(),
                            context,
                        ),
                        explicit_annotation: Some("str".into()),
                        location: Some(create_location(5, 5, 5, 6)),
                        declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                    },
                ),
                (
                    "__match_args__".into(),
                    PysaClassField {
                        type_: PysaType::from_type(
                            &Type::concrete_tuple(vec![
                                context
                                    .answers_context
                                    .answers
                                    .heap()
                                    .mk_class_type(context.answers_context.stdlib.str().clone()),
                                context
                                    .answers_context
                                    .answers
                                    .heap()
                                    .mk_class_type(context.answers_context.stdlib.str().clone()),
                            ]),
                            context,
                        ),
                        explicit_annotation: None,
                        location: None,
                        declaration_kind: None,
                    },
                ),
            ]),
            decorator_callees: HashMap::new(),
        }
    },
);

exported_class_testcase!(
    test_export_class_fields_declared_by_annotation,
    r#"
import typing
class Foo:
    x: int
    y: str
    z: typing.Annotated[bool, "annotation for z"]
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(3, 7, 3, 10),
        )
        .with_fields(HashMap::from([
            (
                "x".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.int(), context),
                    explicit_annotation: Some("int".to_owned()),
                    location: Some(create_location(4, 5, 4, 6)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                },
            ),
            (
                "y".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.str(), context),
                    explicit_annotation: Some("str".to_owned()),
                    location: Some(create_location(5, 5, 5, 6)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                },
            ),
            (
                "z".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(
                        context.answers_context.stdlib.bool(),
                        context,
                    ),
                    explicit_annotation: Some(
                        "typing.Annotated[bool, \"annotation for z\"]".to_owned(),
                    ),
                    location: Some(create_location(6, 5, 6, 6)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                },
            ),
        ]))
    },
);

exported_class_testcase!(
    test_export_class_fields_assigned_in_body,
    r#"
import typing
class Foo:
    def __init__(self, x: int, y: str, z: bool) -> None:
        self.x: int = x
        self.y: str = y
        self.z: typing.Annotated[bool, "annotation for z"] = z
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(3, 7, 3, 10),
        )
        .with_fields(HashMap::from([
            (
                "x".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.int(), context),
                    explicit_annotation: Some("int".to_owned()),
                    location: Some(create_location(5, 14, 5, 15)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DefinedInMethod),
                },
            ),
            (
                "y".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.str(), context),
                    explicit_annotation: Some("str".to_owned()),
                    location: Some(create_location(6, 14, 6, 15)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DefinedInMethod),
                },
            ),
            (
                "z".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(
                        context.answers_context.stdlib.bool(),
                        context,
                    ),
                    explicit_annotation: Some(
                        "typing.Annotated[bool, \"annotation for z\"]".to_owned(),
                    ),
                    location: Some(create_location(7, 14, 7, 15)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DefinedInMethod),
                },
            ),
        ]))
    },
);

exported_class_testcase!(
    test_export_dataclass,
    r#"
from dataclasses import dataclass
@dataclass(frozen=True)
class Foo:
    x: int
    y: str

    def get(self) -> int:
        return self.x
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(4, 7, 4, 10),
        )
        .with_is_dataclass(true)
        .with_fields(HashMap::from([
            (
                "x".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.int(), context),
                    explicit_annotation: Some("int".to_owned()),
                    location: Some(create_location(5, 5, 5, 6)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                },
            ),
            (
                "y".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.str(), context),
                    explicit_annotation: Some("str".to_owned()),
                    location: Some(create_location(6, 5, 6, 6)),
                    declaration_kind: Some(PysaClassFieldDeclaration::DeclaredByAnnotation),
                },
            ),
            (
                "__dataclass_fields__".into(),
                PysaClassField {
                    type_: PysaType::from_type(
                        &context.answers_context.answers.heap().mk_class_type(
                            context.answers_context.stdlib.dict(
                                context
                                    .answers_context
                                    .answers
                                    .heap()
                                    .mk_class_type(context.answers_context.stdlib.str().clone()),
                                context.answers_context.answers.heap().mk_any_implicit(),
                            ),
                        ),
                        context,
                    ),
                    explicit_annotation: None,
                    location: None,
                    declaration_kind: None,
                },
            ),
            (
                "__match_args__".into(),
                PysaClassField {
                    type_: PysaType::from_type(
                        &Type::concrete_tuple(vec![
                            context
                                .answers_context
                                .answers
                                .heap()
                                .mk_class_type(context.answers_context.stdlib.str().clone()),
                            context
                                .answers_context
                                .answers
                                .heap()
                                .mk_class_type(context.answers_context.stdlib.str().clone()),
                        ]),
                        context,
                    ),
                    explicit_annotation: None,
                    location: None,
                    declaration_kind: None,
                },
            ),
        ]))
        .with_decorator_callees(HashMap::from([(
            create_location(3, 2, 3, 11),
            vec![Target::Function(get_function_ref(
                "dataclasses",
                "dataclass",
                context,
            ))],
        )]))
    },
);

exported_class_testcase!(
    test_export_class_decorator,
    r#"
def decorator(c):
    return c

@decorator
class Foo:
    pass
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(6, 7, 6, 10),
        )
        .with_decorator_callees(HashMap::from([(
            create_location(5, 2, 5, 11),
            vec![Target::Function(get_function_ref(
                "test",
                "decorator",
                context,
            ))],
        )]))
    },
);

exported_class_testcase!(
    test_export_class_decorator_factory,
    r#"
def decorator(x):
    return lambda f: f

@decorator(1)
class Foo:
    pass
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(6, 7, 6, 10),
        )
        .with_decorator_callees(HashMap::from([(
            create_location(5, 2, 5, 11),
            vec![Target::Function(get_function_ref(
                "test",
                "decorator",
                context,
            ))],
        )]))
    },
);

exported_class_testcase!(
    test_export_class_multiple_decorators,
    r#"
def d1(f):
    return f

def d2(f):
    return f

@d1
@d2
class Foo:
    pass
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(10, 7, 10, 10),
        )
        .with_decorator_callees(HashMap::from([
            (
                create_location(8, 2, 8, 4),
                vec![Target::Function(get_function_ref("test", "d1", context))],
            ),
            (
                create_location(9, 2, 9, 4),
                vec![Target::Function(get_function_ref("test", "d2", context))],
            ),
        ]))
    },
);

exported_class_testcase!(
    test_export_private_attribute,
    r#"
import typing
class Foo:
    def __init__(self, x: int) -> None:
        self.__x: int = x
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(3, 7, 3, 10),
        )
        .with_fields(HashMap::from([(
            "__x".into(),
            PysaClassField {
                type_: PysaType::from_class_type(context.answers_context.stdlib.int(), context),
                explicit_annotation: Some("int".to_owned()),
                location: Some(create_location(5, 14, 5, 17)),
                declaration_kind: Some(PysaClassFieldDeclaration::DefinedInMethod),
            },
        )]))
    },
);

// When the user declares both __x and _Foo__x, pyrefly emits both as separate
// fields. Pysa handles this by skipping the private-name entry when the mangled
// form already exists. This test documents the current pyrefly behavior.
exported_class_testcase!(
    test_export_private_attribute_with_explicit_mangled_form,
    r#"
class Foo:
    __x: int = 1
    _Foo__x: str = "hello"
"#,
    &|context: &ModuleContext| {
        create_simple_class(
            "Foo",
            0,
            ScopeParent::TopLevel,
            create_location(2, 7, 2, 10),
        )
        .with_fields(HashMap::from([
            (
                "__x".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.int(), context),
                    explicit_annotation: Some("int".to_owned()),
                    location: Some(create_location(3, 5, 3, 8)),
                    declaration_kind: Some(PysaClassFieldDeclaration::AssignedInBody),
                },
            ),
            (
                "_Foo__x".into(),
                PysaClassField {
                    type_: PysaType::from_class_type(context.answers_context.stdlib.str(), context),
                    explicit_annotation: Some("str".to_owned()),
                    location: Some(create_location(4, 5, 4, 12)),
                    declaration_kind: Some(PysaClassFieldDeclaration::AssignedInBody),
                },
            ),
        ]))
    },
);

// A sentinel under a bare `Final` or `ClassVar` is a `DefinedWithoutAssign` field, whose
// annotation the class export reads like any other.
#[test]
fn test_export_bare_qualifier_sentinel_field_annotation() {
    let code = r#"
from typing import ClassVar, Final
from typing_extensions import Sentinel

class Foo:
    PLAIN: Final = 1
    MARKER: Final = Sentinel("MARKER")
    FLAG: ClassVar = Sentinel("FLAG")
"#;
    let state = create_state("test", code);
    let transaction = state.transaction();
    let handles = transaction.handles();
    let module_ids = ModuleIds::new(&handles);
    let test_module_handle = get_handle_for_module_name("test", &transaction);
    let resolver = PysaResolver::new_for_test(
        &transaction,
        &module_ids,
        test_module_handle.dupe(),
        &handles,
    );
    let context = ModuleContext {
        answers_context: ModuleAnswersContext::create(
            test_module_handle.dupe(),
            &transaction,
            &module_ids,
        ),
        resolver: &resolver,
    };

    let foo = export_all_classes(&context)
        .into_values()
        .find(|class_definition| class_definition.name == "Foo")
        .expect("expected an exported class `Foo`");
    let explicit_annotation = |name: &str| {
        foo.fields
            .iter()
            .find(|(field_name, _)| field_name.as_str() == name)
            .unwrap_or_else(|| panic!("expected an exported field `{name}`"))
            .1
            .explicit_annotation
            .clone()
    };
    assert!(
        explicit_annotation("PLAIN").is_some(),
        "a bare `Final` on an ordinary class-body assignment is exported"
    );
    assert_eq!(explicit_annotation("MARKER"), Some("Final".to_owned()));
    assert_eq!(explicit_annotation("FLAG"), Some("ClassVar".to_owned()));
}

/// A module that the app imports from a Python environment outside any config is checked only in
/// the app's environment, so the id of one of its classes is read from that copy of the module.
#[test]
fn test_class_id_of_a_class_checked_in_the_importer_environment() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();
    fs::create_dir_all(root.join("app")).unwrap();
    fs::create_dir_all(root.join("env")).unwrap();
    fs::write(
        root.join("app").join(ConfigFile::PYREFLY_FILE_NAME),
        "site-packages-path = ['../env']\nskip-interpreter-query = true\n",
    )
    .unwrap();
    fs::write(
        root.join("env").join("foo.py"),
        "class A: ...\nclass Foo: ...\n",
    )
    .unwrap();
    fs::write(
        root.join("app").join("main.py"),
        "import foo\nx = foo.Foo()\n",
    )
    .unwrap();
    let state = State::new(default_config_finder(None), TEST_THREAD_COUNT);
    let main = handle_from_module_path(
        &state,
        ModulePath::filesystem(root.join("app").join("main.py")),
    );
    let mut transaction = state.new_transaction(Require::Everything, None);
    transaction.run(&[main.dupe()], Require::Everything, None);
    let foo = transaction
        .import_handle(&main, ModuleName::from_str("foo"), None)
        .finding()
        .unwrap();
    assert!(foo.importer_site_package_path().is_some());

    let handles = [main.dupe(), foo.dupe()];
    let module_ids = ModuleIds::new(&handles);
    let resolver = PysaResolver::new_for_test(&transaction, &module_ids, main.dupe(), &handles);
    let foo_context = ModuleAnswersContext::create(foo.dupe(), &transaction, &module_ids);
    let answers = transaction.get_answers(&foo).unwrap();
    let type_env = transaction.type_env(&foo);
    let class = answers
        .bindings()
        .keys::<KeyClass>()
        .filter_map(|idx| answers.get_idx(idx).unwrap().0)
        .find(|class| class.name(&type_env).as_str() == "Foo")
        .unwrap();
    // `Foo` is the second class of `foo`.
    assert_eq!(resolver.class_id(&class), ClassId::from_int(1));
    assert_eq!(foo_context.class_id(&class), ClassId::from_int(1));
}
