/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;

use dupe::Dupe;
use pretty_assertions::assert_eq;
use ruff_python_ast::name::Name;
use serde::Serialize;
use starlark_map::small_map::SmallMap;

use crate::report::pysa::call_graph::FunctionTrait;
use crate::report::pysa::captured_variable::CaptureKind;
use crate::report::pysa::captured_variable::ModuleCapturedVariables;
use crate::report::pysa::captured_variable::collect_captured_variables_for_module;
use crate::report::pysa::captured_variable::export_captured_variables_for_module;
use crate::report::pysa::collect::CollectNoDuplicateKeys;
use crate::report::pysa::context::ModuleAnswersContext;
use crate::report::pysa::context::ModuleContext;
use crate::report::pysa::context::PysaResolver;
use crate::report::pysa::function::FunctionRef;
use crate::report::pysa::module::ModuleIds;
use crate::test::pysa::call_graph::split_module_class_and_identifier;
use crate::test::pysa::utils::create_state;
use crate::test::pysa::utils::get_handle_for_module_name;

fn create_captured_variable(name: &str) -> Name {
    Name::from(name)
}

#[derive(Debug, Hash, Eq, PartialEq, Clone, Serialize, PartialOrd, Ord)]
struct FunctionRefForTest {
    module_name: String,
    identifier: String,
}

impl FunctionTrait for FunctionRefForTest {}

impl FunctionRefForTest {
    fn from_definition_ref(function_ref: FunctionRef) -> Self {
        Self {
            module_name: function_ref.module_name.to_string(),
            identifier: function_ref.function_name.to_string(),
        }
    }

    fn from_string(string: &str) -> Self {
        let (module_name, _defining_class, identifier) = split_module_class_and_identifier(string);
        Self {
            module_name,
            identifier,
        }
    }
}

fn captured_variables_from_actual(
    captures: ModuleCapturedVariables<FunctionRef>,
    module_name: &str,
) -> SmallMap<Name, HashMap<Name, FunctionRefForTest>> {
    captures
        .into_iter()
        .map(|(function, captures)| {
            let captures = captures
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        match v {
                            CaptureKind::Local(v) => FunctionRefForTest::from_definition_ref(v),
                            CaptureKind::Global => FunctionRefForTest {
                                module_name: module_name.to_owned(),
                                identifier: "__top_level__".to_owned(),
                            },
                        },
                    )
                })
                .collect::<HashMap<Name, FunctionRefForTest>>();
            (function.function_name, captures)
        })
        .collect_no_duplicate_keys()
        .unwrap()
}

fn captured_variables_from_expected(
    captures: HashMap<Name, Vec<(Name, &str)>>,
) -> SmallMap<Name, HashMap<Name, FunctionRefForTest>> {
    captures
        .into_iter()
        .map(|(function, captures)| {
            (
                function,
                captures
                    .into_iter()
                    .map(|(k, v)| (k, FunctionRefForTest::from_string(v)))
                    .collect::<HashMap<Name, FunctionRefForTest>>(),
            )
        })
        .collect_no_duplicate_keys()
        .unwrap()
}

/// Call `f` with the context of the module `module_name`, whose code is `python_code`.
fn with_module_context(module_name: &str, python_code: &str, f: impl FnOnce(&ModuleContext)) {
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
    f(&context)
}

fn test_exported_captured_variables(
    module_name: &str,
    python_code: &str,
    expected_captures: HashMap<Name, Vec<(Name, &str)>>,
) {
    with_module_context(module_name, python_code, |context| {
        let expected_captures = captured_variables_from_expected(expected_captures);
        let actual_captures = captured_variables_from_actual(
            collect_captured_variables_for_module(context),
            module_name,
        );

        assert_eq!(expected_captures, actual_captures);
    });
}

#[macro_export]
macro_rules! exported_captured_variables_testcase {
    ($name:ident, $code:literal, $expected:expr,) => {
        #[test]
        fn $name() {
            $crate::test::pysa::captured_variables::test_exported_captured_variables(
                "test", $code, $expected,
            );
        }
    };
}

exported_captured_variables_testcase!(
    test_export_simple_captured_variable,
    r#"
def foo():
    x = 0
    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

// A variable bound by a `match` capture and then captured by an inner function is NOT resolved to
// its defining function today: `definition_to_function_map` is built only from assignment and
// parameter bindings, so the capture's binding chain never reaches a mapped definition. This is a
// pre-existing gap (identical on the pre-D113824734 baseline), not a consequence of `PatternCapture`
// being a definition boundary. Documented here per review request; update if captures become
// resolvable.
exported_captured_variables_testcase!(
    test_capture_from_match_pattern_unresolved,
    r#"
def outer(funcs: list):
    match funcs:
        case [f]:
            def inner():
                return f
"#,
    HashMap::new(),
);

// A function defined after a loop reads the value that the loop's join gives.
exported_captured_variables_testcase!(
    test_export_capture_through_loop,
    r#"
def foo(xs):
    x = 0
    for _ in xs:
        x = 1
    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

// A function defined in a loop reads the value of a name where it is defined, after a write to an
// attribute of the name.
exported_captured_variables_testcase!(
    test_export_capture_through_attribute_write,
    r#"
def foo(x):
    x.y = 1
    for _ in range(3):
        def inner():
            print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

// A class body reads the value of a name where it is defined, after writes to an attribute and an
// item of the name.
exported_captured_variables_testcase!(
    test_export_class_body_capture_through_attribute_and_item_writes,
    r#"
def foo(x, y):
    x.z = 1
    y[0] = 1
    class Bar:
        a = x
        b = y
"#,
    HashMap::from([(
        "$class_toplevel".into(),
        vec![
            (create_captured_variable("x"), "test.foo"),
            (create_captured_variable("y"), "test.foo"),
        ]
    ),]),
);

// A definition under `nonlocal` defines the variable of the function that owns it, so a read that
// reaches both it and a definition in the owner captures the variable from the owner.
exported_captured_variables_testcase!(
    test_export_capture_assigned_under_nonlocal,
    r#"
def foo(x=None):
    def bar():
        nonlocal x
        if x is None:
            x = 1
        def baz():
            return x
        return baz
    return bar
"#,
    HashMap::from([
        (
            "bar".into(),
            vec![(create_captured_variable("x"), "test.foo")]
        ),
        (
            "baz".into(),
            vec![(create_captured_variable("x"), "test.foo")]
        ),
    ]),
);

// The same, with the walk reaching the definition under `nonlocal` after the owner's.
exported_captured_variables_testcase!(
    test_export_capture_assigned_under_nonlocal_on_later_branch,
    r#"
def foo(x=None):
    def bar():
        nonlocal x
        if x is not None:
            pass
        else:
            x = 1
        def baz():
            return x
        return baz
    return bar
"#,
    HashMap::from([
        (
            "bar".into(),
            vec![(create_captured_variable("x"), "test.foo")]
        ),
        (
            "baz".into(),
            vec![(create_captured_variable("x"), "test.foo")]
        ),
    ]),
);

// A read sees its definition through any number of narrows.
exported_captured_variables_testcase!(
    test_export_capture_through_many_narrows,
    r#"
def foo(x: int | None):
    if x is not None:
        if x is not None:
            if x is not None:
                if x is not None:
                    if x is not None:
                        if x is not None:
                            if x is not None:
                                if x is not None:
                                    if x is not None:
                                        if x is not None:
                                            if x is not None:
                                                def inner():
                                                    print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_parameter,
    r#"
def foo(x):
    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_list_append,
    r#"
def foo():
    x = []
    def inner():
        x.append(1)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_nested,
    r#"
def foo():
    x = []
    def inner():
        def nested():
            print(x)
"#,
    HashMap::from([(
        "nested".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_shadowing,
    r#"
def foo():
    x = []
    def inner(x):
        print(x)
"#,
    HashMap::new(),
);

exported_captured_variables_testcase!(
    test_export_capture_shadowing_parameter,
    r#"
def foo(x):
    def inner(x):
        print(x)
"#,
    HashMap::new(),
);

exported_captured_variables_testcase!(
    test_export_capture_unpack,
    r#"
def foo():
    x, y = [], []
    def inner():
        x.append(1)
        y.append(2)
"#,
    HashMap::from([(
        "inner".into(),
        vec![
            (create_captured_variable("x"), "test.foo"),
            (create_captured_variable("y"), "test.foo")
        ]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_usage_before_declaration,
    r#"
def foo():
    def inner():
        x.append(1)
    
    x = []
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_nonlocal,
    r#"
def foo():
    x = 1

    def inner():
        nonlocal x
        x = 2
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_nested_nonlocal,
    r#"
def foo():
    x = 1

    def inner():
        def nested():
            nonlocal x
            x = 2
"#,
    HashMap::from([(
        "nested".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_parameter_reassigned,
    r#"
def foo(x):
    x = 0

    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_captured_variable_with_updates,
    r#"
def foo():
    x = []
    x.append(1)
    print(x)

    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_narrowed,
    r#"
def int_or_str(cond) -> int | str:
    return 1 if cond else "1"

def foo(cond):
    x = int_or_str(cond)
    if isinstance(x, str):
        return
    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_conditional_definition,
    r#"
def foo(cond):
    if cond:
        x = 1
    else:
        x = 2
    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    ),]),
);

exported_captured_variables_testcase!(
    test_export_capture_global,
    r#"
g = 1
def foo():
    global g
    g = 2
"#,
    HashMap::from([(
        "foo".into(),
        vec![(create_captured_variable("g"), "test.__top_level__")]
    ),]),
);

// A name that only a function binds, through `global`, is a global of the module: a read of it in
// another function, and the declaring function's own `global` statement, capture the global, not a
// variable of the declaring function.
exported_captured_variables_testcase!(
    test_export_capture_global_without_module_definition,
    r#"
def setter():
    global g
    g = 1
def reader():
    print(g)
"#,
    HashMap::from([
        (
            "setter".into(),
            vec![(create_captured_variable("g"), "test.__top_level__")]
        ),
        (
            "reader".into(),
            vec![(create_captured_variable("g"), "test.__top_level__")]
        ),
    ]),
);

// The owner `foo` binds `x` with a `for` loop, and each class body writes `x` under `nonlocal`.
// Every definition of `x` belongs to `foo`, so `inner`, whose read reaches both writes, captures
// `x` from `foo`.
exported_captured_variables_testcase!(
    test_export_capture_nonlocal_in_class_bodies_with_owner_bound_by_loop,
    r#"
def foo(xs, c):
    for x in xs:
        pass
    if c:
        class A:
            nonlocal x
            x = 1
    else:
        class B:
            nonlocal x
            x = 2
    def inner():
        print(x)
"#,
    HashMap::from([(
        "inner".into(),
        vec![(create_captured_variable("x"), "test.foo")]
    )]),
);

// The captured variables of a function are written in the order of their first reads, not in the
// order of a hash map, which changes from run to run. With eight variables, a hash map is very
// unlikely to give that order by chance.
#[test]
fn test_export_captured_variables_in_source_order() {
    with_module_context(
        "test",
        r#"
def foo():
    a = 0
    b = 0
    c = 0
    d = 0
    e = 0
    f = 0
    g = 0
    h = 0
    def bar():
        return (h, g, f, e, d, c, b, a)
"#,
        |context| {
            let exported = export_captured_variables_for_module(
                &collect_captured_variables_for_module(context),
            );
            let (_, captures) = exported
                .iter()
                .find(|(function, _)| function.function_name == "bar")
                .unwrap();
            assert_eq!(
                captures
                    .iter()
                    .map(|capture| capture.name.as_str())
                    .collect::<Vec<_>>(),
                vec!["h", "g", "f", "e", "d", "c", "b", "a"],
            );
        },
    );
}
