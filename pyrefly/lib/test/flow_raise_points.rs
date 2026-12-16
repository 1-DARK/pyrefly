/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Where the operations in a `try` body may raise, as the `except` clauses and the `finally` body
//! see the state there.

use std::fmt::Write;

use crate::binding::raises::Op;
use crate::binding::raises::Raise;
use crate::test::util::TestEnv;
use crate::testcase;

// Storing to an attribute or an item calls `__setattr__` or `__setitem__`, and unpacking checks
// the number of values, so each may raise after the writes before it.
testcase!(
    test_store_and_unpack_may_raise,
    r#"
from typing import Literal, assert_type

class Holder:
    value: int

def attribute(holder: Holder) -> None:
    state = 0
    try:
        state = 1
        holder.value = 2
    except AttributeError:
        assert_type(state, Literal[1])
        state = 2
    assert_type(state, Literal[1, 2])

def item(items: list[int]) -> None:
    state = 0
    try:
        state = 1
        items[0] = 2
    except IndexError:
        assert_type(state, Literal[1])
        state = 2
    assert_type(state, Literal[1, 2])

def unpack(items: list[int]) -> None:
    state = 0
    try:
        state = 1
        first, second = items
    except ValueError:
        assert_type(state, Literal[1])
        state = 2
    assert_type(state, Literal[1, 2])
"#,
);

// A call on the right-hand side raises after the writes before it, whatever the target.
testcase!(
    test_unpack_of_call_may_raise,
    r#"
from typing import Literal, assert_type

def split(line: str) -> None:
    state = 0
    try:
        state = 1
        key, value = line.split("=")
    except ValueError:
        assert_type(state, Literal[1])
"#,
);

// A `def` statement evaluates its defaults and applies its decorators where it runs.
testcase!(
    test_definition_defaults_and_decorators_may_raise,
    r#"
from typing import Callable, Literal, assert_type

def make() -> int: ...

def decorate(f: Callable[[], None]) -> Callable[[], None]: ...

def default() -> None:
    state = 0
    try:
        state = 1
        def inner(x: int = make()) -> None: ...
    except Exception:
        assert_type(state, Literal[1])
        state = 2
    assert_type(state, Literal[1, 2])

def decorator() -> None:
    state = 0
    try:
        state = 1
        @decorate
        def inner() -> None: ...
    except Exception:
        assert_type(state, Literal[1])
        state = 2
    assert_type(state, Literal[1, 2])
"#,
);

// A class body stores its names through the namespace's `__setitem__`, which raises only for a
// namespace that a metaclass's `__prepare__` makes, so a store there, of an assignment, a `def`, a
// bare annotation (into `__annotations__`) or a `for` target, is assumed not to raise.
testcase!(
    test_class_body_stores_are_assumed_not_to_raise,
    r#"
from typing import Literal, assert_type

class WithAssignment:
    state = 0
    try:
        name = 1
    except Exception:
        state = 1
    assert_type(state, Literal[0])

class WithDefinition:
    state = 0
    try:
        def method(self) -> None: ...
    except Exception:
        state = 1
    assert_type(state, Literal[0])

class WithAnnotation:
    state = 0
    try:
        name: int
    except Exception:
        state = 1
    assert_type(state, Literal[0])

class WithLoop:
    state = 0
    try:
        for item in [0, 1]:
            pass
    except Exception:
        state = 1
    assert_type(state, Literal[0])
"#,
);

// The arguments of a special form such as `cast` raise where they run.
testcase!(
    test_special_form_arguments_may_raise,
    r#"
from typing import Literal, assert_type, cast

def make() -> object: ...

def f() -> None:
    state = 0
    try:
        state = 1
        value = cast(int, make())
    except ValueError:
        assert_type(state, Literal[1])
"#,
);

// An augmented assignment calls its operator after evaluating its operand, and a failing
// `assert` raises after evaluating its message: both raise after a walrus in them.
testcase!(
    test_raise_after_walrus_in_operand,
    r#"
from typing import Any, Literal, assert_type

def augmented(total: Any) -> None:
    state = 0
    try:
        total += (state := 1)
    except TypeError:
        assert_type(state, Literal[1])

def assertion(value: int | None) -> None:
    state = 0
    try:
        assert value is not None, (state := 1)
    except AssertionError:
        assert_type(state, Literal[1])
"#,
);

// A `for` loop fetches its first item after evaluating its iterable, so it does not raise before
// a walrus in it.
testcase!(
    test_no_raise_before_walrus_in_operand,
    r#"
from typing import assert_type

def iterate() -> None:
    state = 0
    try:
        for item in (state := [1]):
            pass
    except TypeError:
        assert_type(state, list[int])
"#,
);

// An operand after one that always decides a boolean operation never runs, so a call in it raises
// nothing, and a handler does not see the state before it.
testcase!(
    test_operand_after_deciding_operand_does_not_raise,
    r#"
from typing import Literal, assert_type

def check() -> bool: ...

def deciding_and() -> None:
    state = 0
    try:
        state = 1
        _ = False and check()
        state = 2
        check()
    except Exception:
        assert_type(state, Literal[2])

def deciding_or_in_test() -> None:
    state = 0
    try:
        state = 1
        if True or check():
            state = 2
        check()
    except Exception:
        assert_type(state, Literal[2])
"#,
);

// A module-level name that shadows a builtin holds the builtin until the module binds it, so a
// read of it before its definition does not raise. A read of a module-level name that no builtin
// has, or of a function's local before its assignment, raises.
testcase!(
    test_read_before_definition_raises_unless_it_finds_builtin,
    r#"
from typing import Literal, assert_type

def g() -> None: ...

state = 0
try:
    state = 1
    f = open
    state = 2
    g()
except NameError:
    assert_type(state, Literal[2])

def open(path: str) -> None: ...

other = 0
try:
    other = 1
    h = later  # E: `later` is uninitialized
    other = 2
    g()
except NameError:
    assert_type(other, Literal[1, 2])

later = 1

def in_function() -> None:
    local = 0
    try:
        local = 1
        f = len  # E: `len` is uninitialized
        local = 2
        g()
        len = 3
    except NameError:
        assert_type(local, Literal[1, 2])
"#,
);

// A `continue` in a `try` statement in a loop leaves the statement before the loop's condition is
// tested again, so its `except` clauses do not catch what that test raises, and the `try`
// statements around the loop do.
testcase!(
    test_loop_retest_runs_outside_try_in_loop,
    r#"
from typing import Literal, assert_type

def f(flag: object) -> None:
    state = 0
    while flag:
        state = 1
        try:
            continue
        except Exception:
            assert_type(state, Literal[1])
            state = 2
    assert_type(state, Literal[0, 1])

def g(items: list[int]) -> None:
    state = None
    try:
        for _ in items:
            try:
                state = 1
                continue
            except KeyError:
                pass
    except Exception:
        assert_type(state, Literal[1] | None)
"#,
);

// Iterating a display of literals into a generator whose element cannot raise, and `assert True`,
// cannot raise.
testcase!(
    test_operations_that_cannot_raise_in_try,
    r#"
from typing import Literal, assert_type

def generator() -> None:
    state = 0
    try:
        state = 1
        lazy = (item for item in [0, 1])
        state = 2
    except ValueError:
        pass
    assert_type(state, Literal[2])

def always_true() -> None:
    state = 0
    try:
        state = 1
        assert True
        state = 2
    except AssertionError:
        pass
    assert_type(state, Literal[2])
"#,
);

// `from m import a, b` binds `a` before importing `b` fails, as `import a, b` does.
testcase!(
    test_from_import_binds_earlier_names_before_later_one_fails,
    r#"
try:
    from os import path, sep
except ImportError:
    path  # E: `path` may be uninitialized
    sep  # E: `sep` is uninitialized
    path = sep = None
"#,
);

// A comprehension fetches each item after the one before it is evaluated, so its handler sees
// the assignment expressions of the earlier items, and so does a generator expression, whose body
// is taken to run where the expression is.
testcase!(
    test_comprehension_fetch_raises_after_earlier_items,
    r#"
from typing import Iterator, assert_type

def compute(value: int) -> int: ...
def values() -> Iterator[int]: ...

def comprehension() -> None:
    latest = None
    try:
        [(latest := compute(value)) for value in values()]
    except Exception:
        assert_type(latest, int | None)

def generator() -> None:
    latest = None
    try:
        items = ((latest := compute(value)) for value in values())
    except Exception:
        assert_type(latest, int | None)
"#,
);

// A context manager's `__exit__` runs on every way out of its body, and may raise in the state
// that way leaves.
testcase!(
    test_with_exit_raises_on_every_way_out,
    r#"
from typing import Literal, assert_type

class Lock:
    def __enter__(self) -> None: ...
    def __exit__(self, *args: object) -> None: ...

def on_break(items: list[int]) -> None:
    state = None
    for _ in items:
        try:
            with Lock():
                state = 1
                break
        except Exception:
            assert_type(state, Literal[1] | None)

def on_return() -> None:
    state = None
    try:
        with Lock():
            state = 1
            return
    except Exception:
        assert_type(state, Literal[1] | None)

def on_return_from_try_in_body() -> None:
    state = None
    try:
        with Lock():
            try:
                state = 1
                return
            except KeyError:
                pass
    except Exception:
        assert_type(state, Literal[1] | None)
"#,
);

// Reading or deleting a name of the scope that no path has set raises for certain, so the handler
// sees the name unset there.
testcase!(
    test_read_of_unset_name_raises,
    r#"
from typing import Literal, assert_type

def read() -> None:
    try:
        value  # E: `value` is uninitialized
    except NameError:
        assert_type(value, Literal[3])  # E: `value` is uninitialized
    value = 3

def delete(flag: bool) -> None:
    try:
        del value  # E: `value` is uninitialized
        value = 1
        print(flag)
    except Exception:
        assert_type(value, Literal[1])  # E: `value` may be uninitialized
"#,
);

// Deleting a name that no path has set raises in every kind of scope: a class body deletes a name
// from its own namespace, though it reads one it has not set from the enclosing scopes.
testcase!(
    test_delete_of_unset_name_raises_in_every_scope,
    r#"
from typing import Literal, assert_type

def function() -> None:
    state = 0
    try:
        del value  # E: `value` is uninitialized
        state = 1
    except NameError:
        state = 2
    assert_type(state, Literal[1, 2])

class Body:
    state = 0
    try:
        del value  # E: `value` is uninitialized
        state = 1
    except NameError:
        state = 2
    assert_type(state, Literal[1, 2])

state = 0
try:
    del value  # E: `value` is uninitialized
    state = 1
except NameError:
    state = 2
assert_type(state, Literal[1, 2])
"#,
);

// A generator expression's body runs when the generator is iterated, which is taken to be where
// the expression is, as for its walrus targets, so a handler around it sees the states in its
// element.
testcase!(
    test_generator_element_raises,
    r#"
from typing import Literal, assert_type

def check(value: int) -> int: ...

def consume(items: list[int]) -> None:
    state = 0
    try:
        list(check((state := 9)) + check((state := 10)) for _ in items)
    except Exception:
        assert_type(state, Literal[0, 9, 10])
"#,
);

/// Where a row's statement runs.
#[derive(Clone, Copy)]
enum Body {
    Function,
    /// A class body, which stores its names in the class's namespace.
    Class,
}

/// A statement that runs an operation, after `x = 1` in a `try` body.
struct Row {
    name: &'static str,
    body: Body,
    statement: &'static [&'static str],
    /// The values of `x` where the statement's other operations raise.
    others: &'static [&'static str],
    /// The values of `x` where the operation raises.
    raises: &'static [&'static str],
}

/// Every operation, each of which `rows` gives its rows.
const OPS: &[Op] = &[
    Op::Expression(Raise::Never),
    Op::Expression(Raise::Certain),
    Op::Expression(Raise::Assumed),
    Op::Expression(Raise::IfUnset),
    Op::TruthTest,
    Op::Fetch,
    Op::LoopRetest,
    Op::AttributeStore,
    Op::ItemStore,
    Op::Unpacking,
    Op::AugmentedRead,
    Op::AugmentedOperator,
    Op::ClassNamespaceStore,
    Op::Decorator,
    Op::MetaclassCall,
    Op::SpecialFormCall,
    Op::Import,
    Op::FromImportName,
    Op::WithEnter,
    Op::WithExit,
    Op::Pattern,
    Op::FailingAssert,
    Op::Raise,
];

/// The rows that run `op`, by an exhaustive match, so that every operation has rows.
fn rows(op: Op) -> &'static [Row] {
    match op {
        Op::Expression(Raise::Never) => &[Row {
            name: "expression_never",
            body: Body::Function,
            statement: &["y = (1, 2)"],
            others: &[],
            raises: &["1"],
        }],
        Op::Expression(Raise::Certain) => &[Row {
            name: "expression_certain",
            body: Body::Function,
            statement: &["y = begin()"],
            others: &[],
            raises: &["1"],
        }],
        Op::Expression(Raise::Assumed) => &[Row {
            name: "expression_assumed",
            body: Body::Function,
            statement: &["y = holder.value"],
            others: &[],
            raises: &["1"],
        }],
        Op::Expression(Raise::IfUnset) => &[Row {
            name: "expression_if_unset",
            body: Body::Function,
            statement: &["y = x"],
            others: &[],
            raises: &["1"],
        }],
        Op::TruthTest => &[Row {
            name: "truth_test",
            body: Body::Function,
            statement: &["if flag:", "    pass"],
            others: &[],
            raises: &["1"],
        }],
        Op::Fetch => &[Row {
            name: "fetch",
            body: Body::Function,
            statement: &["y = [0 for _ in items]"],
            others: &[],
            raises: &["1"],
        }],
        Op::LoopRetest => &[Row {
            name: "loop_retest",
            body: Body::Function,
            statement: &["while flag:", "    x = 3"],
            others: &["1"],
            raises: &["3"],
        }],
        Op::AttributeStore => &[Row {
            name: "attribute_store",
            body: Body::Function,
            statement: &["holder.value = 3"],
            others: &[],
            raises: &["1"],
        }],
        Op::ItemStore => &[Row {
            name: "item_store",
            body: Body::Function,
            statement: &["items[0] = 3"],
            others: &[],
            raises: &["1"],
        }],
        // Unpacking raises before it stores a target.
        Op::Unpacking => &[Row {
            name: "unpacking",
            body: Body::Function,
            statement: &["x, y = pair"],
            others: &[],
            raises: &["1"],
        }],
        // The read runs before the value, and the operator and the store after it.
        Op::AugmentedRead => &[Row {
            name: "augmented_read",
            body: Body::Function,
            statement: &["items[0] += (x := 3)"],
            others: &["3"],
            raises: &["1"],
        }],
        // The operator raises before the store.
        Op::AugmentedOperator => &[Row {
            name: "augmented_operator",
            body: Body::Function,
            statement: &["x += 3"],
            others: &[],
            raises: &["1"],
        }],
        Op::ClassNamespaceStore => &[Row {
            name: "class_namespace_store",
            body: Body::Class,
            statement: &["y = 3"],
            others: &[],
            raises: &["1"],
        }],
        Op::Decorator => &[Row {
            name: "decorator",
            body: Body::Function,
            statement: &["@identity", "def inner() -> None: ..."],
            others: &[],
            raises: &["1"],
        }],
        Op::MetaclassCall => &[Row {
            name: "metaclass_call",
            body: Body::Function,
            statement: &["class Inner:", "    pass"],
            others: &[],
            raises: &["1"],
        }],
        Op::SpecialFormCall => &[Row {
            name: "special_form_call",
            body: Body::Function,
            statement: &["T = TypeVar(\"T\")"],
            others: &[],
            raises: &["1"],
        }],
        Op::Import => &[Row {
            name: "import",
            body: Body::Function,
            statement: &["import os"],
            others: &[],
            raises: &["1"],
        }],
        // The second name is imported after the first is bound.
        Op::FromImportName => &[Row {
            name: "from_import_name",
            body: Body::Function,
            statement: &["from os import sep as x, path"],
            others: &["1"],
            raises: &["LiteralString"],
        }],
        // Entering raises before the target is bound.
        Op::WithEnter => &[Row {
            name: "with_enter",
            body: Body::Function,
            statement: &["with manager as x:", "    pass"],
            others: &["None"],
            raises: &["1"],
        }],
        Op::WithExit => &[Row {
            name: "with_exit",
            body: Body::Function,
            statement: &["with manager:", "    x = 3"],
            others: &["1"],
            raises: &["3"],
        }],
        Op::Pattern => &[Row {
            name: "pattern",
            body: Body::Function,
            statement: &["match flag:", "    case Holder():", "        pass"],
            others: &[],
            raises: &["1"],
        }],
        // A failing assertion raises after its message, on the path on which its test is false.
        Op::FailingAssert => &[
            Row {
                name: "failing_assert",
                body: Body::Function,
                statement: &["assert flag, (x := 3)"],
                others: &["1"],
                raises: &["3"],
            },
            Row {
                name: "failing_assert_without_message",
                body: Body::Function,
                statement: &["assert not (x := 3) is flag"],
                others: &[],
                raises: &["3"],
            },
        ],
        Op::Raise => &[Row {
            name: "raise",
            body: Body::Function,
            statement: &["if flag:", "    x = 3", "    raise error"],
            others: &["1"],
            raises: &["3"],
        }],
    }
}

/// The type of a value of `x` in `values`, which are integer literals and type names.
fn type_of(values: &[&str]) -> String {
    let mut literals: Vec<u8> = values
        .iter()
        .filter_map(|value| value.parse().ok())
        .collect();
    literals.sort_unstable();
    literals.dedup();
    let literals: Vec<String> = literals.iter().map(|value| value.to_string()).collect();
    let mut parts = vec![format!("Literal[{}]", literals.join(", "))];
    parts.extend(
        ["LiteralString", "None"]
            .into_iter()
            .filter(|name| values.contains(name))
            .map(str::to_owned),
    );
    parts.join(" | ")
}

// Every operation in a `try` body, after `x = 1` and after a call that raises before it: the
// `except` clause sees `x` where the operation raises if `Op::records` records it, and where the
// statement's other operations raise. A function per row, named after it.
fn env_operation_raise_points() -> TestEnv {
    let mut code = String::from(
        "from typing import Callable, Literal, LiteralString, TypeVar, assert_type\n\nclass Holder:\n    value: int\n\nclass Manager:\n    def __enter__(self) -> None: ...\n    def __exit__(self, *args: object) -> None: ...\n\ndef begin() -> None: ...\n\ndef identity(f: Callable[[], None]) -> Callable[[], None]: ...\n",
    );
    for op in OPS {
        for row in rows(*op) {
            let mut values = vec!["0"];
            values.extend(row.others);
            if op.records() {
                values.extend(row.raises);
            }
            writeln!(
                code,
                "\ndef op_{}(items: list[int], flag: object, holder: Holder, pair: tuple[int, int], error: Exception, manager: Manager) -> None:",
                row.name
            )
            .unwrap();
            let indent = match row.body {
                Body::Function => 4,
                Body::Class => {
                    code.push_str("    class Namespace:\n");
                    8
                }
            };
            writeln!(
                code,
                "{:indent$}x = 0\n{:indent$}try:\n{:indent$}    begin()\n{:indent$}    x = 1",
                "", "", "", ""
            )
            .unwrap();
            for line in row.statement {
                writeln!(code, "{:indent$}    {line}", "").unwrap();
            }
            writeln!(
                code,
                "{:indent$}    x = 2\n{:indent$}except Exception:\n{:indent$}    assert_type(x, {})",
                "",
                "",
                "",
                type_of(&values)
            )
            .unwrap();
        }
    }
    TestEnv::one("operations", &code)
}

testcase!(
    test_operation_raise_points,
    env_operation_raise_points(),
    r#"
import operations
"#,
);

// A class statement evaluates its decorators, then its bases and keywords, and only then runs its
// body and calls its metaclass, so those raise in the state its header's assignment expressions
// leave. A `def` statement evaluates its decorators, defaults and annotations before its
// decorators are applied.
testcase!(
    test_definition_raises_after_its_header,
    r#"
from typing import Callable, Literal, assert_type

class Meta(type): ...

class Flagged:
    def __init_subclass__(cls, flag: int) -> None: ...

class Base: ...

def keep(c: type) -> type: ...

def identity(f: Callable[..., None]) -> Callable[..., None]: ...

def make() -> int: ...

def metaclass_keyword() -> None:
    try:
        class C(metaclass=(m := Meta)): ...
    except Exception:
        assert_type(m, type[Meta])

def metaclass_keyword_after_value() -> None:
    m = None
    try:
        class C(metaclass=(m := Meta)): ...
    except Exception:
        assert_type(m, type[Meta])

def decorated_class() -> None:
    m = None
    try:
        @keep
        class C(metaclass=(m := Meta)): ...
    except Exception:
        assert_type(m, type[Meta])

def keyword() -> None:
    n = None
    try:
        class C(Flagged, flag=(n := 3)): ...
    except Exception:
        assert_type(n, Literal[3])

def base() -> None:
    b = None
    try:
        class C((b := Base)): ...  # E: Invalid expression form for base class
    except Exception:
        assert_type(b, type[Base])

def default() -> None:
    x = None
    try:
        def f(a: int = (x := 1), b: int = make()) -> None: ...
    except Exception:
        assert_type(x, Literal[1])

def decorated_function() -> None:
    x = None
    try:
        @identity
        def f(a: int = (x := 1)) -> None: ...
    except Exception:
        assert_type(x, Literal[1])
"#,
);
