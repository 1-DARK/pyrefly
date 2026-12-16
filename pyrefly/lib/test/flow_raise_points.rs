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

// Deleting a name that may be unset raises `NameError`; deleting an item calls `__delitem__`.
// Deleting a local that every path has set cannot raise.
testcase!(
    test_delete_may_raise,
    r#"
from typing import Literal, assert_type

def maybe_unset(flag: bool) -> None:
    if flag:
        value = 1
    state = 0
    try:
        state = 1
        del value  # E: `value` may be uninitialized
    except NameError:
        assert_type(state, Literal[1])
        state = 2
    assert_type(state, Literal[1, 2])

def item(items: list[int]) -> None:
    state = 0
    try:
        state = 1
        del items[0]
    except IndexError:
        assert_type(state, Literal[1])

def set_local() -> None:
    value = 1
    state = 0
    try:
        state = 1
        del value
    except NameError:
        state = 2
    assert_type(state, Literal[1])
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

// A `for` loop fetches its first item after evaluating its iterable, and a call runs after its
// arguments, so neither raises before a walrus in them.
testcase!(
    test_no_raise_before_walrus_in_operand,
    r#"
from typing import Literal, assert_type

def consume(value: int) -> int: ...

def iterate() -> None:
    state = 0
    try:
        for item in (state := [1]):
            pass
    except TypeError:
        assert_type(state, list[int])

def call() -> None:
    try:
        _ = consume(value := 1)
    finally:
        assert_type(value, Literal[1])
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

// Testing the loop's condition again after a pass through the body may raise in the state the
// body leaves. The first test reads a parameter, which is set.
testcase!(
    test_loop_retest_may_raise,
    r#"
from typing import Literal, assert_type

def retest(value: int | None) -> None:
    state = 0
    try:
        while value is not None:
            state = 1
            del value
    except NameError:
        assert_type(state, Literal[1])
"#,
);

// Reading a name that a path may leave unset raises in the state of that path, so the `except`
// clauses see the name possibly unset, though the read counts the name as set after it.
testcase!(
    test_read_of_possibly_unset_name_raises_where_unset,
    r#"
def f(flag: bool) -> None:
    if flag:
        value = 1
    try:
        print(value)  # E: `value` may be uninitialized
    except Exception:
        print(value)  # E: `value` may be uninitialized
"#,
);

// A handler that only the read of a name that may be unset reaches sees the path where the read
// raised, so the code after the `try` statement sees the handler's write.
testcase!(
    test_read_of_possibly_unset_name_reaches_handler,
    r#"
from typing import Literal, assert_type

def cond() -> bool: ...

def f() -> None:
    if cond():
        x = 1
    try:
        x  # E: `x` may be uninitialized
    except NameError:
        x = 0
    assert_type(x, Literal[0, 1])
"#,
);

// A `finally` body raises again in the states where an exception entered it, as an `except`
// clause sees them, so a handler that only an attribute read reaches through the body still sees
// a name unset there.
testcase!(
    test_finally_reraises_states_of_assumed_points,
    r#"
from typing import Literal, assert_type

class Holder:
    attr: int

def reraised(h: Holder) -> None:
    try:
        try:
            x = h.attr
        finally:
            pass
    except AttributeError:
        print(x)  # E: `x` is uninitialized

def reraised_twice(h: Holder) -> None:
    try:
        try:
            try:
                x = h.attr
            finally:
                pass
        finally:
            pass
    except AttributeError:
        print(x)  # E: `x` is uninitialized

def written_in_finally(h: Holder) -> None:
    try:
        try:
            x = h.attr
        finally:
            x = 2
    except AttributeError:
        assert_type(x, Literal[2])

def set_before_read(h: Holder) -> None:
    try:
        try:
            x = 1
            y = h.attr
        finally:
            pass
    except AttributeError:
        assert_type(x, Literal[1])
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

// A walrus in a test that runs on some paths of a `finally` body only is still one of the body's
// writes, so the code after the statement sees its target as the body leaves it.
testcase!(
    test_finally_walrus_in_later_test,
    r#"
from typing import Literal, assert_type

def run() -> None: ...

def label() -> str: ...

def in_elif(flag: bool) -> None:
    value = 0
    try:
        run()
    finally:
        if flag:
            pass
        elif (value := label()):
            pass
    assert_type(value, Literal[0] | str)

def in_guard(subject: object) -> None:
    value = 0
    try:
        run()
    finally:
        match subject:
            case int() if (value := label()):
                pass
    assert_type(value, Literal[0] | str)
"#,
);

// A walrus in a nested function's or class's header (a decorator, a default, a base, or an
// annotation the module evaluates eagerly) is evaluated in the `finally` body's scope, so it is one
// of the body's writes, which a `return` through the body leaves with.
testcase!(
    test_finally_walrus_in_decorator,
    r#"
from typing import Any, reveal_type

def keep(f: Any) -> Any: ...

def in_decorator() -> None:
    y = None
    try:
        try:
            return
        finally:
            @(y := keep)
            def f() -> None: ...
    finally:
        reveal_type(y)  # E: revealed type: (f: Any) -> Any
"#,
);

// So is a walrus in a parameter default.
testcase!(
    test_finally_walrus_in_default,
    r#"
from typing import Literal, assert_type

def in_default() -> None:
    y = None
    try:
        try:
            return
        finally:
            def f(a: int = (y := 1)) -> None: ...
    finally:
        assert_type(y, Literal[1])
"#,
);

// So is a walrus in a nested class's base or keyword, or in a nested function's annotation that
// the module evaluates eagerly.
testcase!(
    test_finally_walrus_in_class_header_and_annotation,
    r#"
from typing import Literal, assert_type

class Base: ...

class Flagged:
    def __init_subclass__(cls, flag: int) -> None: ...

def in_base() -> None:
    y = None
    try:
        try:
            return
        finally:
            class C((y := Base)): ...  # E: Invalid expression form for base class
    finally:
        assert_type(y, type[Base])

def in_keyword() -> None:
    y = None
    try:
        try:
            return
        finally:
            class C(Flagged, flag=(y := 3)): ...
    finally:
        assert_type(y, Literal[3])

def in_parameter_annotation() -> None:
    y = None
    try:
        try:
            return
        finally:
            def f(a: (y := int)) -> None: ...
    finally:
        assert_type(y, type[int])

def in_return_annotation() -> None:
    y = None
    try:
        try:
            return
        finally:
            def f() -> (y := int): ...
    finally:
        assert_type(y, type[int])
"#,
);

// A postponed annotation is not evaluated, so a walrus in it is not one of the `finally` body's
// writes. CPython rejects a walrus in an annotation under `from __future__ import annotations` at
// compile time, so this only pins how the binder treats it.
testcase!(
    test_finally_walrus_in_postponed_annotation,
    r#"
from __future__ import annotations
from typing import assert_type

def in_annotation() -> None:
    y = None
    try:
        try:
            return
        finally:
            def f(a: (y := int)) -> None: ...
    finally:
        assert_type(y, None)
"#,
);

// A walrus in a nested function's or lambda's body binds in that body's scope, which runs later,
// so it is not one of the `finally` body's writes.
testcase!(
    test_finally_walrus_in_nested_body,
    r#"
from typing import assert_type

def in_function_body() -> None:
    y = None
    try:
        try:
            return
        finally:
            def f() -> None:
                (y := 1)
    finally:
        assert_type(y, None)

def in_lambda_body() -> None:
    y = None
    try:
        try:
            return
        finally:
            g = lambda: (y := 1)
    finally:
        assert_type(y, None)
"#,
);

// An assumed raise point leaves a name unset only where no certain path sets it, and then only on
// the paths that leave it unset: the values it has on the others stay.
testcase!(
    test_assumed_point_keeps_set_values,
    r#"
from typing import Literal, assert_type

class Holder:
    value: int

def run(holder: Holder, flag: bool) -> None:
    state = 1
    if flag:
        del state
    try:
        holder.value
        state = 5
    finally:
        assert_type(state, Literal[1, 5])
"#,
);

// A class body reads a class-local it may not have set from the module's globals on the paths that
// did not set it, as `LOAD_NAME` does, but master's binder reads it as possibly unset there. The
// read's raise point agrees with that error, so a `finally` body sees the name unset where the read
// may raise. Once the binder reads the global there, both errors go, and `y` and `w` are
// `Literal[1, '']`.
testcase!(
    bug = "A class body does not read a possibly unset class-local from the module's globals",
    test_class_body_read_raises_where_the_read_may_be_unset,
    r#"
from typing import Literal, assert_type

def cond() -> bool: ...

x = ""
z = ""

class AtModule:
    if cond():
        x = 1
    try:
        y = x  # E: `x` may be uninitialized
    finally:
        assert_type(y, Literal[1])  # E: `y` may be uninitialized

def in_function() -> None:
    z = 0
    class InFunction:
        if cond():
            z = 1
        try:
            w = z  # E: `z` may be uninitialized
        finally:
            assert_type(w, Literal[1])  # E: `w` may be uninitialized

# Without a global, the read raises `NameError` where the class body did not set the name, so
# both errors are right.
class NoGlobal:
    if cond():
        v = 1
    try:
        u = v  # E: `v` may be uninitialized
    finally:
        assert_type(u, Literal[1])  # E: `u` may be uninitialized
"#,
);

// A certain raise point has the values its path wrote at an earlier, assumed point.
testcase!(
    test_certain_point_after_assumed_point,
    r#"
from typing import Literal, assert_type

class Holder:
    value: int

def run() -> None: ...

def after_write(holder: Holder) -> None:
    state = 0
    try:
        run()
        del state
        other = holder.value
        run()
    except Exception:
        assert_type(state, Literal[0])  # E: `state` may be uninitialized

def after_attribute_delete(holder: Holder) -> None:
    state = 0
    try:
        run()
        del state
        del holder.value
        run()
    except Exception:
        assert_type(state, Literal[0])  # E: `state` may be uninitialized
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
    Op::DeleteUnsetName,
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
    Op::Reraise,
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
        // Reading a name that a path leaves unset raises in the state of that path.
        Op::Expression(Raise::Certain) => &[
            Row {
                name: "expression_certain",
                body: Body::Function,
                statement: &["y = begin()"],
                others: &[],
                raises: &["1"],
            },
            Row {
                name: "possibly_unset_read",
                body: Body::Function,
                statement: &[
                    "if flag:",
                    "    y = 3",
                    "x = 3",
                    "z = y  # E: `y` may be uninitialized",
                ],
                others: &["1"],
                raises: &["3"],
            },
        ],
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
        // Deleting a name raises in the state of the paths that leave it unset.
        Op::DeleteUnsetName => &[Row {
            name: "delete_unset_name",
            body: Body::Function,
            statement: &[
                "if flag:",
                "    y = 3",
                "x = 3",
                "del y  # E: `y` may be uninitialized",
            ],
            others: &["1"],
            raises: &["3"],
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
        // A `finally` body that an exception ran raises it again from its end.
        Op::Reraise => &[Row {
            name: "reraise",
            body: Body::Function,
            statement: &["try:", "    begin()", "    x = 3", "finally:", "    x = 4"],
            others: &[],
            raises: &["4"],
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

// Leaving an `except ... as e` clause deletes `e`, also when the clause raises, so the `finally`
// body or the enclosing handler that the clause's exception reaches sees `e` unset. A `finally`
// body inside the clause runs before the deletion.
testcase!(
    test_exception_name_is_deleted_where_its_clause_raises,
    r#"
def may_fail() -> None: ...
def log(error: Exception) -> None: ...

def to_finally() -> None:
    try:
        may_fail()
    except Exception as e:
        log(e)
    finally:
        print(e)  # E: `e` is uninitialized

def to_enclosing_handler() -> None:
    try:
        try:
            may_fail()
        except ValueError as e:
            raise RuntimeError(e)
    except RuntimeError:
        print(e)  # E: `e` is uninitialized

def finally_in_clause() -> None:
    try:
        may_fail()
    except Exception as e:
        try:
            log(e)
        finally:
            print(e)
"#,
);

/// A construct between a write and an enclosing `except` clause.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Construct {
    /// A `try` statement whose `except` clause catches some exceptions.
    Except,
    /// A `try` statement with an empty `finally` body.
    Finally,
    /// A `with` statement, whose context manager's `__exit__` may raise.
    With,
    /// A `for` loop, whose fetch of the next item may raise.
    Loop,
}

/// How control leaves the innermost body after the write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Jump {
    Break,
    Continue,
    Return,
    Raise,
    FallThrough,
}

impl Construct {
    const ALL: [Construct; 4] = [
        Construct::Except,
        Construct::Finally,
        Construct::With,
        Construct::Loop,
    ];

    fn name(self) -> &'static str {
        match self {
            Construct::Except => "except",
            Construct::Finally => "finally",
            Construct::With => "with",
            Construct::Loop => "loop",
        }
    }
}

impl Jump {
    const ALL: [Jump; 5] = [
        Jump::Break,
        Jump::Continue,
        Jump::Return,
        Jump::Raise,
        Jump::FallThrough,
    ];

    fn name(self) -> &'static str {
        match self {
            Jump::Break => "break",
            Jump::Continue => "continue",
            Jump::Return => "return",
            Jump::Raise => "raise",
            Jump::FallThrough => "fall_through",
        }
    }

    /// Whether the `except` clause around `stack`, outermost first, sees the write before the
    /// jump in the innermost body: whether something that may raise and reach it runs after the
    /// write. A `raise` does. A context manager's `__exit__` runs on every way out of its body,
    /// and a loop fetches its next item on every way back to its head. A `try` statement adds
    /// nothing: its `except` clause may not catch what is raised, and its `finally` body is
    /// empty.
    fn sees_write(self, stack: &[Construct]) -> bool {
        let has = |constructs: &[Construct], construct| constructs.contains(&construct);
        match self {
            Jump::Raise => true,
            Jump::Return => has(stack, Construct::With),
            Jump::FallThrough => has(stack, Construct::With) || has(stack, Construct::Loop),
            // The loop the jump goes back to fetches its next item.
            Jump::Continue => true,
            Jump::Break => {
                let target = stack
                    .iter()
                    .rposition(|construct| *construct == Construct::Loop)
                    .expect("a `break` is in a loop");
                let (outside, inside) = (&stack[..target], &stack[target + 1..]);
                // The managers between the jump and the loop exit, then the code after the loop
                // falls through the constructs around it.
                has(inside, Construct::With)
                    || has(outside, Construct::With)
                    || has(outside, Construct::Loop)
            }
        }
    }
}

// Every way control leaves a body after a write, across every construct between the write and an
// enclosing `except` clause, one or two deep: the clause sees the write exactly when something that
// may raise runs after it (see `Jump::sees_write`). A function per case, named after its jump and
// its constructs from the outermost one.
fn env_writes_before_jumps() -> TestEnv {
    let mut code = String::from(
        "from typing import Literal, assert_type\n\nclass Manager:\n    def __enter__(self) -> None: ...\n    def __exit__(self, *args: object) -> None: ...\n\ndef begin() -> None: ...\n",
    );
    let stacks = Construct::ALL
        .iter()
        .map(|construct| vec![*construct])
        .chain(
            Construct::ALL
                .iter()
                .flat_map(|outer| Construct::ALL.iter().map(move |inner| vec![*outer, *inner])),
        );
    for stack in stacks {
        for jump in Jump::ALL {
            if matches!(jump, Jump::Break | Jump::Continue) && !stack.contains(&Construct::Loop) {
                continue;
            }
            let name: Vec<&str> = [jump.name()]
                .into_iter()
                .chain(stack.iter().map(|construct| construct.name()))
                .collect();
            writeln!(
                code,
                "\ndef {}(items: list[int], error: Exception) -> None:\n    x = None\n    try:\n        begin()",
                name.join("_")
            )
            .unwrap();
            let mut indent = 8;
            for construct in &stack {
                let header = match construct {
                    Construct::Except | Construct::Finally => "try:",
                    Construct::With => "with Manager():",
                    Construct::Loop => "for _ in items:",
                };
                writeln!(code, "{:indent$}{header}", "").unwrap();
                indent += 4;
            }
            writeln!(code, "{:indent$}x = 1", "").unwrap();
            match jump {
                Jump::Break | Jump::Continue | Jump::Return => {
                    writeln!(code, "{:indent$}{}", "", jump.name()).unwrap()
                }
                Jump::Raise => writeln!(code, "{:indent$}raise error", "").unwrap(),
                Jump::FallThrough => {}
            }
            for construct in stack.iter().rev() {
                indent -= 4;
                match construct {
                    Construct::Except => writeln!(
                        code,
                        "{:indent$}except KeyError:\n{:indent$}    pass",
                        "", ""
                    )
                    .unwrap(),
                    Construct::Finally => {
                        writeln!(code, "{:indent$}finally:\n{:indent$}    pass", "", "").unwrap()
                    }
                    Construct::With | Construct::Loop => {}
                }
            }
            let expected = if jump.sees_write(&stack) {
                "Literal[1] | None"
            } else {
                "None"
            };
            writeln!(
                code,
                "    except Exception:\n        assert_type(x, {expected})"
            )
            .unwrap();
        }
    }
    TestEnv::one("cases", &code)
}

testcase!(
    test_writes_before_jumps,
    env_writes_before_jumps(),
    r#"
import cases
"#,
);
