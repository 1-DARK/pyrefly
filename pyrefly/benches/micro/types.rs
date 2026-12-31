/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Microbenchmarks of type system features: enums and exhaustiveness, protocols, type
//! parameters, narrowing by patterns and `isinstance`, typed dicts, overloads, constructors,
//! contextual typing under union hints, nested contexts and failed hinted attempts, attribute and
//! method dispatch, and return type inference.

use std::fmt::Write as _;
use std::sync::Arc;

use criterion::Criterion;
use criterion::criterion_group;
use dupe::Dupe;
use pyrefly::library::library::library::library::FileContents;
use pyrefly::library::library::library::library::Require;

use crate::BENCH_FILE;
use crate::check_module;
use crate::check_module_error_counts;
use crate::checked;
use crate::joined;
use crate::measure;
use crate::measure_module;

/// Enum with `count` members followed by a read of every member. Exercises enum
/// member resolution; well-typed, so no errors.
fn enum_member_reads(count: usize) -> String {
    let members = joined(count, "\n", |i| format!("    K{i} = {i}"));
    let reads = joined(count, "\n", |i| format!("_ = Palette.K{i}"));
    format!("from enum import Enum\nclass Palette(Enum):\n{members}\n{reads}")
}

/// Enum with `count` members followed by one `.value` access through the enum
/// instance type. The resulting type is the union of all member value literals.
fn enum_value_access_source(count: usize) -> String {
    let members = joined(count, "\n", |i| format!("    K{i} = \"V{i}\""));
    format!(
        "from enum import Enum\nclass Palette(Enum):\n{members}\n\
         def read(member: Palette) -> object:\n    return member.value"
    )
}

/// Exhaustive `match` over a `count`-member enum with `assert_never` in the
/// wildcard arm. Because every member is covered, the wildcard is unreachable
/// and the snippet type checks clean.
fn exhaustive_match(count: usize) -> String {
    let members = joined(count, "\n", |i| format!("    S{i} = {i}"));
    let arms = joined(count, "\n", |i| {
        format!("        case Phase.S{i}:\n            return {i}")
    });
    format!(
        "from enum import Enum\nfrom typing import assert_never\n\
         class Phase(Enum):\n{members}\n\
         def classify(p: Phase) -> int:\n    match p:\n{arms}\n        case _:\n            assert_never(p)"
    )
}

/// `matches` non-exhaustive matches over `int`, each with `arms` literal cases.
/// The open-type diagnostic is disabled by default, so all exhaustiveness work
/// performed for these matches is discarded.
fn disabled_open_match_exhaustiveness(matches: usize, arms: usize) -> String {
    let arms = joined(arms, "\n", |i| {
        format!("        case {i}:\n            return {i}")
    });
    joined(matches, "\n", |i| {
        format!("def classify_{i}(value: int) -> int:\n    match value:\n{arms}\n    return -1\n")
    })
}

/// A `Protocol` with `methods` members and a class implementing all of them with
/// the wrong return type, assigned to the protocol `bindings` times. Each binding
/// is one structural-mismatch error, so the snippet is expected to report
/// exactly `bindings` errors.
fn protocol_binding_mismatch(methods: usize, bindings: usize) -> String {
    let decls = joined(methods, "\n", |i| {
        format!("    def step{i}(self) -> int: ...")
    });
    let wrong = joined(methods, "\n", |i| {
        format!("    def step{i}(self) -> str:\n        return \"\"")
    });
    let uses = joined(bindings, "\n", |i| format!("bound{i}: Runner = Concrete()"));
    format!(
        "from typing import Protocol\n\
         class Runner(Protocol):\n{decls}\n\
         class Concrete:\n{wrong}\n{uses}"
    )
}

/// Check a class against a protocol `checks` times. The `methods` methods of each return the
/// protocol or the class itself, so checking a member leads back to the check in progress. With
/// `errors`, the last member doesn't match.
fn recursive_protocol_checks(methods: usize, checks: usize, errors: bool) -> String {
    let declare = |returns: &str, last: &str| {
        let methods = joined(methods, "\n", |i| {
            format!("    def foo{i}(self) -> {returns}: ...")
        });
        format!("{methods}\n    def bar(self) -> {last}: ...")
    };
    let foo = declare("Foo", "int");
    let a = declare("A", if errors { "str" } else { "int" });
    let checks = joined(checks, "\n", |i| format!("x{i}: Foo = a"));
    format!(
        "from __future__ import annotations\n\
         from typing import Protocol\n\
         class Foo(Protocol):\n{foo}\n\
         class A:\n{a}\n\
         a = A()\n{checks}\n"
    )
}

/// Union of `count` dataclasses read back through an exhaustive class-pattern
/// `match`. Exercises union construction plus pattern narrowing; no errors.
fn union_pattern_read(count: usize) -> String {
    let classes = joined(count, "\n", |i| {
        format!("@dataclass\nclass Node{i}:\n    weight: int")
    });
    let members = joined(count, " | ", |i| format!("Node{i}"));
    let arms = joined(count, "\n", |i| {
        format!("        case Node{i}():\n            return node.weight")
    });
    format!(
        "from dataclasses import dataclass\n{classes}\n\
         def total(node: {members}) -> int:\n    match node:\n{arms}"
    )
}

/// An `if`/`elif` `isinstance` ladder narrowing a union of `count` classes down
/// to a `str` return. Exercises isinstance-based narrowing; no errors.
fn isinstance_chain(count: usize) -> String {
    let classes = joined(count, "\n", |i| format!("class Tag{i}: ..."));
    let members = joined(count, " | ", |i| format!("Tag{i}"));
    let branches = joined(count, "\n", |i| {
        let kw = if i == 0 { "if" } else { "elif" };
        format!("    {kw} isinstance(value, Tag{i}):\n        return \"Tag{i}\"")
    });
    format!(
        "{classes}\n\
         def name_of(value: {members}) -> str:\n{branches}\n    return \"unknown\""
    )
}

/// A `*args: Any` function invoked with `count` positional int literals. Gradual
/// typing accepts the call, so no errors.
fn variadic_any_call(count: usize) -> String {
    let args = joined(count, ", ", |i| i.to_string());
    format!("from typing import Any\ndef accept(*args: Any) -> None: ...\naccept({args})")
}

/// A generic function with `count` `T`-typed parameters called with a rotating
/// mix of literal types, forcing the solver to join them into a single `T`. No
/// errors.
fn typevar_join(count: usize) -> String {
    let params = joined(count, ", ", |i| format!("p{i}: T"));
    let args = joined(count, ", ", |i| match i % 4 {
        0 => i.to_string(),
        1 => format!("\"lit{i}\""),
        2 => format!("{i}.25"),
        _ => "False".to_owned(),
    });
    format!(
        "from typing import TypeVar\nT = TypeVar(\"T\")\ndef unify({params}) -> T: ...\nunify({args})"
    )
}

/// A dict literal with `count` string keys and rotating value types, which
/// Pyrefly infers as an anonymous TypedDict. Exercises that inference; no errors.
fn inferred_typed_dict(count: usize) -> String {
    let entries = joined(count, ", ", |i| {
        let value = match i % 4 {
            0 => i.to_string(),
            1 => format!("\"val{i}\""),
            2 => "True".to_owned(),
            _ => "None".to_owned(),
        };
        format!("\"field{i}\": {value}")
    });
    format!("mapping = {{{entries}}}")
}

/// A union of `members` TypedDicts whose fields refer back to the union, followed by
/// `body`. Libraries that describe a schema this way make checks against the union
/// expensive if they scale with the number of members times the size of each
/// member's fields.
fn typed_dict_union(members: usize, body: &str) -> String {
    let classes = joined(members, "\n", |i| {
        format!(
            "class Foo{i}(TypedDict):\n    kind: Literal['k{i}']\n    child: NotRequired[Node]\n    maybe: NotRequired[Node | None]\n    children: NotRequired[list[Node]]"
        )
    });
    let names = joined(members, ", ", |i| format!("Foo{i}"));
    format!(
        "from __future__ import annotations\nfrom typing import Literal, NotRequired, TypedDict, Union\n{classes}\nNode = Union[{names}]\n{body}"
    )
}

/// A generic class whose six legacy type parameters all have defaults, two of which name other
/// parameters, two aliases that specialize it with some arguments left to their defaults, and
/// `functions` functions with parameters of types built from the aliases. With `errors`, each
/// function assigns six values, of the class and of standard library classes with defaulted
/// parameters, to `int`, so every error displays types whose trailing arguments equal their
/// defaults. Otherwise each function passes its parameters to eight functions that take
/// protocols, which compares and hashes the types.
fn defaulted_type_params(functions: usize, errors: bool) -> String {
    let header = "from collections.abc import AsyncGenerator, Collection, Generator, Iterable, Mapping, Sized\n\
         from contextlib import AbstractContextManager\n\
         from typing import Generic, TypeVar\n\
         A = TypeVar(\"A\", default=int)\n\
         B = TypeVar(\"B\", default=str)\n\
         C = TypeVar(\"C\", default=bytes)\n\
         D = TypeVar(\"D\", default=list[A])\n\
         E = TypeVar(\"E\", default=dict[B, C])\n\
         F = TypeVar(\"F\", default=None)\n\
         class Foo(Generic[A, B, C, D, E, F]): ...\n\
         Bar = Foo[int]\n\
         Baz = Foo[Foo[int]]\n\
         def gen() -> Generator[int, None, None]: ...\n\
         def agen() -> AsyncGenerator[str, None]: ...\n\
         def cm() -> AbstractContextManager[bytes]: ...\n\
         def items(x: Iterable[Bar]) -> None: ...\n\
         def table(x: Mapping[str, Bar]) -> None: ...\n\
         def size(x: Sized) -> None: ...\n\
         def coll(x: Collection[Baz]) -> None: ...\n";
    let body = if errors {
        "    x: int = a\n    x = b\n    x = c\n    x = gen()\n    x = agen()\n    x = cm()\n"
    } else {
        "    items(a)\n    items(b.values())\n    items(d)\n    table(b)\n    size(a)\n    size(b)\n    size(c)\n    coll(c)\n"
    };
    let functions = joined(functions, "", |i| {
        format!(
            "def f{i}(a: list[Bar], b: dict[str, Bar], c: set[Baz], d: tuple[Bar, ...]) -> None:\n{body}"
        )
    });
    format!("{header}{functions}")
}

/// `overloads` `@overload` signatures, each with a distinct parameter type, plus
/// `calls` calls that rotate through matching argument literals so every branch
/// is resolved. Exercises overload dispatch; one error, because the `bool` signature is shadowed
/// by the `int` signature.
fn overload_resolution(overloads: usize, calls: usize) -> String {
    const TYPES: [&str; 10] = [
        "int",
        "str",
        "float",
        "bool",
        "bytes",
        "list[int]",
        "None",
        "tuple[int, ...]",
        "dict[str, int]",
        "set[int]",
    ];
    const ARGS: [&str; 10] = [
        "7",
        "\"a\"",
        "1.5",
        "False",
        "b\"z\"",
        "[9]",
        "None",
        "(4, 5)",
        "{\"k\": 6}",
        "{1, 3}",
    ];
    let mut src = String::from("from typing import overload\n");
    for i in 0..overloads {
        let ty = TYPES[i % TYPES.len()];
        let _ = writeln!(src, "@overload\ndef choose(x: {ty}) -> {ty}: ...");
    }
    src.push_str("def choose(x): return x\n");
    for i in 0..calls {
        let _ = writeln!(src, "r{i} = choose({})", ARGS[i % ARGS.len()]);
    }
    src
}

/// `overloads` `@overload` signatures whose inputs pair a class with a protocol that the other
/// classes lack a member of, so every pair of signatures has disjoint inputs and incompatible
/// returns. Exercises the overload consistency checks, which compare every pair of signatures;
/// no errors.
fn overload_consistency(overloads: usize) -> String {
    let mut src = String::from("from typing import Protocol, overload\n");
    for i in 0..overloads {
        let _ = writeln!(
            src,
            "class Foo{i}:\n    def __len__(self) -> int: ...\n    def bar{i}(self) -> int: ...\nclass HasBar{i}(Protocol):\n    def __len__(self) -> int: ...\n    def bar{i}(self) -> int: ..."
        );
    }
    for i in 0..overloads {
        let _ = writeln!(
            src,
            "@overload\ndef baz(x: Foo{i} | HasBar{i}, y: list[Foo{i}]) -> Foo{i}: ..."
        );
    }
    src.push_str("def baz(x, y): return x\n");
    src
}

/// `overloads` `@overload` signatures that differ only in a literal first parameter and share
/// three parameters whose type is a union of `members` generic classes specialized with `Any`,
/// plus `calls` functions that pass an unannotated parameter as the first argument. Every
/// signature matches each call, so choosing between them asks, for each shared parameter,
/// whether its type is equivalent in every signature. With `unknown_names`, each call's last
/// argument is an undefined name, so `calls` errors; otherwise none.
fn overload_shared_params(
    members: usize,
    overloads: usize,
    calls: usize,
    unknown_names: bool,
) -> String {
    let classes = joined(members, "\n", |i| format!("class Foo{i}(Generic[T]): ..."));
    let value = joined(members, " | ", |i| format!("Foo{i}[Any]"));
    let signatures = joined(overloads, "\n", |i| {
        format!(
            "@overload\ndef bar(mode: Literal[\"m{i}\"], a: Value, b: Value, c: Value) -> Foo{i}[int]: ..."
        )
    });
    let last = if unknown_names { "missing" } else { "x" };
    let functions = joined(calls, "\n", |i| {
        format!(
            "def baz{i}(mode, x: Foo{}[int]):\n    return bar(mode, x, x, {last})",
            i % members
        )
    });
    format!(
        "from typing import Any, Generic, Literal, TypeVar, overload\nT = TypeVar(\"T\")\n{classes}\nValue = {value} | None\n{signatures}\ndef bar(mode, a, b, c): return a\n{functions}\n"
    )
}

/// Each layer pushes `Base[object]` inward. Treating the leaf's soft diagnostic as
/// a failed contextual attempt makes every layer retry, producing exponential work.
fn nested_generic_constructor_soft_error(depth: usize) -> String {
    let mut expression = "Leaf(lambda x: 0)".to_owned();
    for _ in 0..depth {
        expression = format!("Box({expression})");
    }
    format!(
        r#"
from typing import Generic, TypeVar

T = TypeVar("T", covariant=True)

class Base(Generic[T]): ...

class Box(Base[T], Generic[T]):
    def __init__(self, value: Base[T]) -> None: ...

class Leaf(Base[T], Generic[T]):
    def __init__(self, value: T) -> None: ...

result: Base[object] = {expression}
"#
    )
}

/// Single-key dict displays nested `depth` deep through `f(x: dict[str, T]) -> dict[str, T]`, with
/// a gradual leaf, under a gradual hint. Each call's type variable receives the same nested lower
/// bound twice: from the display inferred under the parameter type, and from the argument check.
/// The erroring cases call `to_bad` wrongly at the leaf (`bad_level` 0), pass `f` an extra argument
/// at level `bad_level`, or give the whole expression a hint it does not fit (`hint`).
fn nested_generic_dict_displays(depth: usize, bad_level: Option<usize>, hint: &str) -> String {
    let leaf_call = if bad_level == Some(0) {
        "to_bad()"
    } else {
        "to_bad(1)"
    };
    let mut expression = format!(r#"{{"k": a, "j": {leaf_call}}}"#);
    for level in 1..=depth {
        let extra = if bad_level == Some(level) { ", 1" } else { "" };
        expression = format!(r#"f({{"k": {expression}}}{extra})"#);
    }
    format!(
        r#"
from typing import Any

class Bad: ...

def to_bad(x: object) -> Bad: ...

def f[T](x: dict[str, T]) -> dict[str, T]: ...

def g(a: Any) -> None:
    x: {hint} = {expression}
"#
    )
}

/// Repeated contextual attempts check each child against the same union hint.
fn nested_init_only_constructor_hints(depth: usize, value_type: &str, callbacks: bool) -> String {
    let callback = if callbacks { "lambda arg: None, " } else { "" };
    let callback_parameter = if callbacks {
        "cb: Callable[[T], None], "
    } else {
        ""
    };
    let mut expression = format!("Node({callback}value)");
    for _ in 1..depth {
        expression = format!("Node({callback}value, {expression})");
    }
    format!(
        r#"
from typing import Callable

class Node[T]:
    def __init__(self, {callback_parameter}value: T, child: "Node[int] | Node[str] | None" = None) -> None: ...

def f(value: {value_type}) -> None:
    root: Node[int] | Node[str] = {expression}
"#
    )
}

/// Models nested trees whose return annotation is a wide union.
/// Each layer should be checked only once.
fn nested_nongeneric_constructor_union_hint(depth: usize) -> String {
    let mut expression = "Z()".to_owned();
    for _ in 0..depth {
        expression = format!("Z({expression})");
    }
    format!(
        r#"
class A: ...
class B: ...
class C: ...
class D: ...
class E: ...
class F: ...

class Z:
    def __init__(self, child: "Renderable | None" = None) -> None: ...

type Renderable = A | B | C | D | E | F | Z | None

def render() -> Renderable:
    return {expression}
"#
    )
}

/// `count` reassignments through a user method returning its own class. Every call walks the Polars
/// dispatch chain but falls through on a `ClassType` receiver, the primary gate that schema tracking
/// costs ordinary method calls nothing.
fn user_method_calls(count: usize) -> String {
    let calls = joined(count, "\n", |_| "c = c.m()".to_owned());
    format!("class C:\n    def m(self) -> \"C\":\n        return self\nc = C()\n{calls}")
}

/// `count` reassignments through builtin `str` methods, exercising the same dispatch chain on a
/// builtin receiver with no errors.
fn builtin_method_calls(count: usize) -> String {
    const METHODS: [&str; 4] = ["upper", "lower", "strip", "title"];
    let calls = joined(count, "\n", |i| {
        format!("s = s.{}()", METHODS[i % METHODS.len()])
    });
    format!("s = \"x\"\n{calls}")
}

/// A class whose method names collide with Polars DataFrame methods, called `count` times. The
/// receiver is a `ClassType`, never a `DataFrame`, so every Polars guard returns `None`.
fn method_name_collision_calls(count: usize) -> String {
    let methods = joined(4, "\n", |i| {
        let name = ["select", "filter", "agg", "group_by"][i];
        format!("    def {name}(self, x: str) -> \"Fake\": return self")
    });
    let calls = joined(count, "\n", |i| match i % 3 {
        0 => "f = f.select(\"a\")".to_owned(),
        1 => "f = f.filter(\"a\")".to_owned(),
        _ => "f = f.group_by(\"a\").agg(\"b\")".to_owned(),
    });
    format!("class Fake:\n{methods}\nf = Fake()\n{calls}")
}

/// `count` instantiations of a trivial class, exercising the constructor-call dispatch in `call.rs`
/// with no errors.
fn constructor_calls(count: usize) -> String {
    let calls = joined(count, "\n", |_| "k = K()".to_owned());
    format!("class K: ...\n{calls}")
}

/// `calls` nests of three calls whose callee has `params` optional parameters besides the one that
/// is passed, so copying the callee costs more than checking the argument. `declaration` makes the
/// callee `foo` from its parameter list. With `error_level`, the call at that nesting level, where 0
/// is the innermost, also gets an unexpected keyword argument, which is one error for each nest.
fn wide_signature_calls(
    declaration: impl Fn(&str) -> String,
    params: usize,
    calls: usize,
    error_level: Option<usize>,
) -> String {
    let params = joined(params, ", ", |i| {
        format!("p{i}: dict[str, list[int]] | None = None")
    });
    let declaration = declaration(&format!("x: object, {params}"));
    let nest = (0..3).fold("1".to_owned(), |argument, level| {
        let bad = if error_level == Some(level) {
            ", bad=1"
        } else {
            ""
        };
        format!("foo({argument}{bad})")
    });
    let calls = joined(calls, "\n", |_| nest.clone());
    format!("{declaration}\n{calls}")
}

/// `calls` calls that pass a function with `params` parameters by position and by keyword, so that
/// copying the type of an argument costs more than checking it against `object`. With `errors`, the
/// parameters are integers, and both arguments of each call are errors.
fn wide_argument_calls(params: usize, calls: usize, errors: bool) -> String {
    let params = joined(params, ", ", |i| format!("p{i}: dict[str, list[int]]"));
    let declared = if errors { "int" } else { "object" };
    let calls = joined(calls, "\n", |_| "bar(foo, y=foo)".to_owned());
    format!(
        "def foo({params}) -> int: ...\ndef bar(x: {declared}, y: {declared}) -> int: ...\n{calls}"
    )
}

/// `count` comment-only lines followed by one statement, so that splitting the source into lines and
/// reading its suppression comments dominate the check. Well-typed, so no errors.
fn comment_lines(count: usize) -> String {
    let comments = joined(count, "\n", |i| format!("# comment {i}"));
    format!("{comments}\nx: int = 1\n")
}

fn pandas_method_calls(count: usize) -> String {
    const METHODS: [&str; 4] = ["head", "drop", "rename", "copy"];
    let calls = joined(count, "\n", |i| {
        format!("df.{}()", METHODS[i % METHODS.len()])
    });
    format!(
        "class DataFrame:\n    def __init__(self, data: object = None) -> None: ...\n    def head(self) -> \"DataFrame\": ...\n    def drop(self) -> \"DataFrame\": ...\n    def rename(self) -> \"DataFrame\": ...\n    def copy(self) -> \"DataFrame\": ...\n\ndf = DataFrame({{\"a\": [1]}})\n{calls}"
    )
}

/// `count` functions without return annotations, each returning a call to the next and the last
/// returning a call to the first. Their return types form one cycle that the solver resolves
/// together, so most of the check goes to tracking which calculations are in progress; no errors.
fn return_inference_cycle(count: usize) -> String {
    joined(count, "\n", |i| {
        format!("def f{i}(x):\n    return f{}(x)", (i + 1) % count)
    })
}

/// `count` functions in the style of a numeric library, each mixing patterns that ordinary code
/// combines: ordering comparisons of attributes and subscripts, one of which guards an
/// initialization, dict and set literals with literal keys, calls to an overloaded function, a
/// generic class whose legacy type parameters have defaults, and a call into a cycle of functions
/// without return annotations. Each function makes two bad assignments whose errors display that
/// class, so `2 * count` errors.
fn numeric_library_module(count: usize) -> String {
    let functions = joined(count, "\n", |i| {
        let keys = joined(8, ", ", |j| format!("\"k{i}_{j}\": {j}"));
        format!(
            r#"
def norm{i}(a, depth):
    return norm{next}(a, depth) if depth else a

def clip{i}(a: Array, b: Array[int], c: Array) -> float:
    if a.lo < a.hi and a.data[0] <= a.data[1]:
        lo = a.lo
    elif b.lo >= b.hi or a[0] > b[1] > {i}:
        lo = b.hi
    else:
        lo = scale(a.lo, 2.0)
    if lo < {i}:
        result = scale(a, lo)
    table = {{{keys}, {i}: "n", ({i}, "t"): None}}
    names = {{"lo", "hi", "name{i}", {i}}}
    wrong: Array[str] = scale(b, 2.0)
    other: Array[bytes] = c
    if lo < {i}:
        return result.hi
    return norm{i}(lo, {i})
"#,
            next = (i + 1) % count
        )
    });
    format!(
        r#"
from typing import Generic, TypeVar, overload

T = TypeVar("T", default=float)
S = TypeVar("S", default=T)

class Array(Generic[T, S]):
    lo: float
    hi: float
    data: list[float]
    def __getitem__(self, i: int) -> float: ...

@overload
def scale(x: int, f: int) -> int: ...
@overload
def scale(x: float, f: float) -> float: ...
@overload
def scale(x: Array[T, S], f: float) -> Array[T, S]: ...
def scale(x, f): return x
{functions}"#
    )
}

/// `members` TypedDicts `Td0`, `Td1`, ... with distinct `kind` tags and the given extra field, joined
/// into the union `Node`.
fn tagged_typed_dicts(members: usize, field: &str) -> String {
    let classes = joined(members, "\n", |i| {
        format!("class Td{i}(TypedDict):\n    kind: Literal['k{i}']\n    {field}")
    });
    let names = joined(members, ", ", |i| format!("Td{i}"));
    format!(
        "from __future__ import annotations\nfrom typing import Literal, TypedDict, Union\n{classes}\nNode = Union[{names}]\n"
    )
}

/// A `list[Node]` literal of `items` dicts, each matching one of the last four of `members` tagged
/// TypedDicts.
fn typed_dict_union_list(members: usize, items: usize) -> String {
    let entries = joined(items, ",\n    ", |j| {
        format!("{{'kind': 'k{}', 'value': {j}}}", members - 1 - j % 4)
    });
    format!(
        "{}items: list[Node] = [\n    {entries},\n]\n",
        tagged_typed_dicts(members, "value: int")
    )
}

/// A dict literal nested `depth` levels deep under a union of `members` TypedDicts whose `child` is
/// `Node | None`, matching the last member at every level.
fn nested_typed_dict_union(members: usize, depth: usize) -> String {
    let mut literal = "None".to_owned();
    for _ in 0..depth {
        literal = format!("{{'kind': 'k{}', 'child': {literal}}}", members - 1);
    }
    format!(
        "{}root: Node = {literal}\n",
        tagged_typed_dicts(members, "child: Node | None")
    )
}

/// `calls` calls of a generic `wrap(C{width-1}())` under the hint `list[C0] | ... | list[C{width-1}]`.
fn generic_call_union_hint(width: usize, calls: usize) -> String {
    let classes = joined(width, "\n", |i| format!("class C{i}: ..."));
    let hint = joined(width, " | ", |i| format!("list[C{i}]"));
    let calls = joined(calls, "\n", |j| {
        format!("x{j}: Hint = wrap(C{}())", width - 1)
    });
    format!("{classes}\ntype Hint = {hint}\ndef wrap[T](x: T) -> list[T]: ...\n{calls}\n")
}

/// `count` lambdas under a union of `width` `Callable` types whose parameter classes each have one
/// distinct method; every body calls the last class's method.
fn lambda_callable_union(width: usize, count: usize) -> String {
    let classes = joined(width, "\n", |i| {
        format!("class P{i}:\n    def m{i}(self) -> int: ...")
    });
    let hint = joined(width, " | ", |i| format!("Callable[[P{i}], int]"));
    let lambdas = joined(count, "\n", |j| {
        format!("cb{j}: Handler = lambda a: a.m{}()", width - 1)
    });
    format!("from typing import Callable\n{classes}\ntype Handler = {hint}\n{lambdas}\n")
}

/// An overloaded `make` whose `overloads` signatures map `list[K{i}]` to `R{i}`, called `calls` times
/// with a list literal matching the last overload under the union of every `R{i}`.
fn overload_union_hint(overloads: usize, calls: usize) -> String {
    let classes = joined(overloads, "\n", |i| {
        format!("class K{i}: ...\nclass R{i}: ...")
    });
    let signatures = joined(overloads, "\n", |i| {
        format!("@overload\ndef make(x: list[K{i}]) -> R{i}: ...")
    });
    let hint = joined(overloads, " | ", |i| format!("R{i}"));
    let calls = joined(calls, "\n", |j| {
        format!("r{j}: Result = make([K{}()])", overloads - 1)
    });
    format!(
        "from typing import overload\n{classes}\ntype Result = {hint}\n{signatures}\ndef make(x): return x\n{calls}\n"
    )
}

/// A well-typed literal of alternating dicts and lists nested `depth` levels deep under a recursive
/// JSON alias.
fn nested_json_literal(depth: usize) -> String {
    let mut literal = "1".to_owned();
    for level in 0..depth {
        literal = if level % 2 == 0 {
            format!("[{level}, 'item', None, {literal}]")
        } else {
            format!("{{'id': {level}, 'name': 'n', 'ok': True, 'items': {literal}}}")
        };
    }
    format!(
        "from typing import TypeAlias\nJSON: TypeAlias = int | str | float | bool | None | list[\"JSON\"] | dict[str, \"JSON\"]\ndoc: JSON = {literal}\n"
    )
}

/// `f(f(...f(innermost)))` nested `depth` times under `hint`, where `f` maps `list[T]` to `list[T]`.
/// The call at level `bad_level` (0 is the innermost) passes an extra argument.
fn nested_generic_calls(
    depth: usize,
    hint: &str,
    innermost: &str,
    bad_level: Option<usize>,
) -> String {
    let mut call = innermost.to_owned();
    for level in 0..depth {
        let extra = if bad_level == Some(level) { ", 1" } else { "" };
        call = format!("f({call}{extra})");
    }
    format!("def f[T](x: list[T]) -> list[T]: ...\nx: {hint} = {call}\n")
}

/// `ident(ident(...ident(1)...))` nested `depth` times, assigned with the given annotation.
fn nested_identity_calls(depth: usize, annotation: &str) -> String {
    let call = (0..depth).fold("1".to_owned(), |call, _| format!("ident({call})"));
    format!("def ident[T](x: T) -> T: ...\ny{annotation} = {call}\n")
}

/// Lambdas nested `depth` deep as the arguments of an `apply` whose `overloads` signatures take a
/// callable of a distinct parameter class and an instance of it; only the last overload accepts the
/// instance, which follows the lambda.
fn nested_overloaded_lambdas(overloads: usize, depth: usize) -> String {
    let last = overloads - 1;
    let classes = joined(overloads, "\n", |i| format!("class A{i}:\n    tag: int"));
    let signatures = joined(overloads, "\n", |i| {
        format!("@overload\ndef apply[R](cb: Callable[[A{i}], R], x: A{i}) -> R: ...")
    });
    let mut body = format!("a{}.tag", depth - 1);
    for level in (0..depth - 1).rev() {
        body = format!(
            "a{level}.tag + apply(lambda a{}: {body}, A{last}())",
            level + 1
        );
    }
    format!(
        "from typing import Callable, overload\n{classes}\n{signatures}\ndef apply(cb, x): return cb(x)\nx: int = apply(lambda a0: {body}, A{last}())\n"
    )
}

/// Three calls of a class whose `__new__` has `overloads` overloads for distinct classes followed by
/// two that take displays, nested through dict and list displays. The innermost call's only display
/// is an empty `{}`, which does not count toward the nesting depth that flattens kept displays.
fn nested_overloaded_display_new(overloads: usize) -> String {
    let classes = joined(overloads, "\n", |i| format!("class C{i}: ..."));
    let signatures = joined(overloads, "\n", |i| {
        format!(
            "    @overload\n    def __new__(cls, spec: type[C{i}], *, meta: dict[str, Any] = ...) -> Spec: ..."
        )
    });
    let call = (0..2).fold("Spec(C0, meta={})".to_owned(), |call, _| {
        format!("Spec({{'names': ['a', 'b'], 'formats': [C1, {call}]}})")
    });
    format!(
        "from __future__ import annotations\nfrom typing import Any, overload\n{classes}\n\
         class Spec:\n{signatures}\n\
         \x20   @overload\n    def __new__(cls, spec: dict[str, list[Any]], *, meta: dict[str, Any] = ...) -> Spec: ...\n\
         \x20   @overload\n    def __new__(cls, spec: list[tuple[str, Any]], *, meta: dict[str, Any] = ...) -> Spec: ...\n\
         \x20   def __new__(cls, spec: Any, *, meta: dict[str, Any] = {{}}) -> Spec: ...\n\
         x = [{call}]\n"
    )
}

/// An annotation nested `depth` levels deep, alternating `dict[str, ... | None]` and `list[...]`,
/// with a matching literal.
fn nested_annotation_literal(depth: usize) -> String {
    let mut ty = "int".to_owned();
    let mut literal = "1".to_owned();
    for level in 0..depth {
        if level % 2 == 0 {
            ty = format!("list[{ty}]");
            literal = format!("[{literal}]");
        } else {
            ty = format!("dict[str, {ty} | None]");
            literal = format!("{{'a': {literal}, 'b': None}}");
        }
    }
    format!("x: {ty} = {literal}\n")
}

/// `x: list[list[...list[int]...]] = [[...["a"]...]]` with `depth` levels: one error at the leaf.
fn nested_list_wrong_leaf(depth: usize) -> String {
    let ty = (0..depth).fold("int".to_owned(), |ty, _| format!("list[{ty}]"));
    let literal = (0..depth).fold("'a'".to_owned(), |e, _| format!("[{e}]"));
    format!("x: {ty} = {literal}\n")
}

/// `lists` `list[int]` literals of `elements` large context-insensitive expressions plus one `str`
/// element each, so every list is one error.
fn list_wrong_element(lists: usize, elements: usize) -> String {
    let element = "o.child.count * n + o.child.child.size() - len(s) // 2 + abs(n - o.count) * 3";
    let lists = joined(lists, "\n", |j| {
        let elements = joined(elements, ", ", |_| element.to_owned());
        format!("    xs{j}: list[int] = [{elements}, 'bad']")
    });
    format!(
        "class Obj:\n    count: int\n    child: \"Obj\"\n    def size(self) -> int: ...\ndef f(o: Obj, n: int, s: str) -> None:\n{lists}\n"
    )
}

/// `count` generic calls whose return type, unified with the hint first, pins type parameters
/// that the arguments contradict.
fn conflicting_return_hint(count: usize) -> String {
    let calls = joined(count, "\n", |j| {
        format!(
            "    a{j}: float = first(ints)\n    b{j}: Sequence[float] = to_list(ints)\n    c{j}: Mapping[str, float] = to_dict(table)\n    d{j}: tuple[float, object] = pair(1, ints)"
        )
    });
    format!(
        "from collections.abc import Iterable, Mapping, Sequence\n\
         def first[T](xs: list[T]) -> T: ...\n\
         def to_list[T](xs: Iterable[T]) -> list[T]: ...\n\
         def to_dict[K, V](d: dict[K, V]) -> dict[K, V]: ...\n\
         def pair[T](x: T, xs: list[T]) -> tuple[T, T]: ...\n\
         def f(ints: list[int], table: dict[str, int]) -> None:\n{calls}\n"
    )
}

/// `count` well-typed functions of everyday contextual patterns: annotated literals, keyword
/// arguments, `sorted` with a key lambda, dataclass construction, comprehensions and `dict.get`.
fn everyday_contextual_module(count: usize) -> String {
    let functions = joined(count, "\n", |i| {
        format!(
            r#"def process{i}(items: list[Item], index: dict[str, list[int]]) -> Item | None:
    names: list[str] = [it.name for it in items]
    by_name: dict[str, Item] = {{it.name: it for it in items}}
    seen: set[str] = {{"a", "b"}}
    ordered = sorted(items, key=lambda it: it.name)
    total: float = sum(it.price for it in items)
    ids = index.get("k{i}", [])
    pairs: list[tuple[str, int]] = [("a", 1), ("b", {i})]
    config: dict[str, int | str | None] = {{"retries": 3, "mode": "fast", "owner": None}}
    extra: list[int] | None = None if ids else []
    item = Item(name="x{i}", price=1.5, tags=["a", "b"])
    if not ordered or item.name in seen:
        return None
    return max(ordered, key=lambda it: it.price)
"#
        )
    });
    format!(
        "from dataclasses import dataclass, field\n\
         @dataclass\n\
         class Item:\n    name: str\n    price: float\n    tags: list[str] = field(default_factory=list)\n\
         {functions}"
    )
}

/// `count` functions and classes whose annotations are names, attributes, generic subscripts and
/// qualifiers, which are inferred once each.
fn annotation_heavy_source(count: usize) -> String {
    let definitions = joined(count, "", |i| {
        format!(
            "def f{i}(a: int, b: list[int], c: dict[str, list[int]], d: typing.Optional[str]) -> tuple[int, str]: ...\n\
             class C{i}:\n    x: ClassVar[int] = 0\n    y: Final[list[int]] = []\n    z: Annotated[int, \"m\"] = 1\n\
             v{i}: Final[int] = {i}\n"
        )
    });
    format!("import typing\nfrom typing import Annotated, ClassVar, Final\n{definitions}")
}

fn annotation_heavy_module(c: &mut Criterion) {
    measure(
        c,
        "annotation_heavy_module_2000",
        annotation_heavy_source(2000),
        0,
    );
}

fn comment_heavy_module(c: &mut Criterion) {
    measure(c, "comment_lines_20000", comment_lines(20_000), 0);
}

/// Smoke benchmark validating the harness end-to-end.
fn smoke(c: &mut Criterion) {
    measure(c, "smoke", "x: int = 1".to_owned(), 0);
}

fn enum_members(c: &mut Criterion) {
    measure(c, "enum_member_reads_512", enum_member_reads(512), 0);
}

fn enum_value_access(c: &mut Criterion) {
    for count in [1, 10, 100, 1000] {
        measure(
            c,
            &format!("enum_value_access_{count}"),
            enum_value_access_source(count),
            0,
        );
    }
}

fn enum_exhaustiveness(c: &mut Criterion) {
    measure(c, "exhaustive_match_48", exhaustive_match(48), 0);
}

fn disabled_open_match_exhaustiveness_check(c: &mut Criterion) {
    const MATCHES: usize = 256;
    let code = Arc::new(FileContents::from_source(
        disabled_open_match_exhaustiveness(MATCHES, 8),
    ));
    c.bench_function(
        "disabled_open_match_exhaustiveness_256x8",
        checked(
            || {
                assert_eq!(
                    check_module_error_counts(code.dupe(), "bench", BENCH_FILE, Require::Errors),
                    (0, MATCHES),
                    "benchmark should produce one disabled open-type diagnostic per match"
                )
            },
            || check_module(code.dupe(), "bench", BENCH_FILE),
        ),
    );
}

fn protocol_mismatch(c: &mut Criterion) {
    // 10 bindings each assign a structurally-incompatible impl, so 10 errors.
    measure(
        c,
        "protocol_binding_mismatch_100x10",
        protocol_binding_mismatch(100, 10),
        10,
    );
}

/// Assign a value of a large generic type to a protocol `count` times. The first assignment
/// checks the protocol; the others reuse the module's cached result, so a lookup must not copy
/// the types it compares.
fn protocol_cache_hits(count: usize) -> String {
    let uses = joined(count, "\n", |i| format!("    y{i}: SupportsFoo = x"));
    format!(
        "from typing import Protocol\n\
         class SupportsFoo(Protocol):\n    def foo(self) -> int: ...\n\
         class Foo[T]:\n    def foo(self) -> int: ...\n\
         def bar(x: Foo[dict[str, list[tuple[int, str, bytes, float, complex, bool]]]]) -> None:\n{uses}\n"
    )
}

fn protocol_cache(c: &mut Criterion) {
    measure(c, "protocol_cache_hits_1000", protocol_cache_hits(1000), 0);
}

fn recursive_protocol(c: &mut Criterion) {
    for (name, errors) in [
        ("recursive_protocol_checks_30x300", false),
        ("recursive_protocol_errors_30x300", true),
    ] {
        measure(
            c,
            name,
            recursive_protocol_checks(30, 300, errors),
            if errors { 300 } else { 0 },
        );
    }
}

/// Reading a type parameter's default or bound must stay cheap: displaying a type compares each
/// argument with its parameter's default, and hashing a type hashes its parameters' identities.
fn type_parameter_defaults(c: &mut Criterion) {
    let mut group = c.benchmark_group("type_parameter_defaults");
    for (name, errors, expected_errors) in [
        ("displayed_errors_300", true, 1800),
        ("protocol_checks_300", false, 0),
    ] {
        let code = Arc::new(FileContents::from_source(defaulted_type_params(
            300, errors,
        )));
        group.bench_function(
            name,
            checked(
                || {
                    assert_eq!(
                        check_module(code.dupe(), "bench", BENCH_FILE),
                        expected_errors,
                        "{name}"
                    )
                },
                || check_module(code.dupe(), "bench", BENCH_FILE),
            ),
        );
    }
    group.finish();
}

fn union_narrowing(c: &mut Criterion) {
    measure(c, "union_pattern_read_32", union_pattern_read(32), 0);
}

fn isinstance_narrowing(c: &mut Criterion) {
    measure(c, "isinstance_chain_64", isinstance_chain(64), 0);
}

fn vararg_call(c: &mut Criterion) {
    measure(c, "variadic_any_call_256", variadic_any_call(256), 0);
}

fn typevar_mapping(c: &mut Criterion) {
    measure(c, "typevar_join_256", typevar_join(256), 0);
}

/// Each pair adds bounds to the same key and value variables in the dict constructor.
fn dict_from_pairs(c: &mut Criterion) {
    for count in [500, 1000, 2000] {
        let pairs = joined(count, ",\n", |i| {
            let extra = if i % 3 == 0 { ", C" } else { "" };
            format!(r#"("k{i}", ("v{i}", A, B{extra}))"#)
        });
        measure(
            c,
            &format!("dict_from_pairs_{count}"),
            format!("A = 1\nB = 2\nC = 3\nx = dict([\n{pairs}\n])"),
            0,
        );
    }
}

fn anon_typed_dict(c: &mut Criterion) {
    measure(c, "inferred_typed_dict_64", inferred_typed_dict(64), 0);
}

fn typed_dict_unions(c: &mut Criterion) {
    // Assigning the union to a larger union that contains it.
    measure(
        c,
        "typed_dict_union_widen_60",
        typed_dict_union(60, "def widen(n: Node) -> Node | None:\n    return n\n"),
        0,
    );
    // Contextually typing a nested dict literal against the union. The literal matches the last
    // members, so every other member is tried first.
    measure(
        c,
        "typed_dict_union_literal_60",
        typed_dict_union(
            60,
            "def nested() -> Node:\n    return {'kind': 'k59', 'child': {'kind': 'k58', 'maybe': None}}\n",
        ),
        0,
    );
    // `get` with a default on the union: one overload per field, for every member.
    measure(
        c,
        "typed_dict_union_get_default_60",
        typed_dict_union(
            60,
            "def get_child(n: Node) -> object:\n    return n.get('child', {})\n",
        ),
        0,
    );
}

/// Every sequence supplies all the required names. Comparing the element types
/// through `__getitem__` requires a second structural check on the inner sequence.
fn recursive_protocol_overloads(n: usize, overlap: bool) -> String {
    let mut src = String::from(
        r#"from __future__ import annotations
from typing import Any, Iterator, Protocol, Sequence, overload

class Nested[T](Protocol):
    def __len__(self, /) -> int: ...
    def __contains__(self, value: object, /) -> bool: ...
    def __getitem__(self, index: int, /) -> T | Nested[T]: ...
    def __iter__(self, /) -> Iterator[T | Nested[T]]: ...
    def __reversed__(self, /) -> Iterator[T | Nested[T]]: ...
    def count(self, value: Any, /) -> int: ...
    def index(self, value: Any, /) -> int: ...
"#,
    );
    for i in 0..n {
        let _ = writeln!(src, "class Foo{i}: ...\nclass Bar{i}: ...");
    }
    for i in 0..n {
        let _ = writeln!(src, "@overload\ndef baz(x: Nested[Foo{i}], /) -> int: ...");
    }
    for i in 0..n {
        let element = if overlap { "Foo" } else { "Bar" };
        let _ = writeln!(
            src,
            "@overload\ndef baz(x: Sequence[Sequence[{element}{i}]] | Bar{i}, /) -> str: ..."
        );
    }
    src.push_str("def baz(x: Any, /) -> Any: ...\n");
    src
}

fn overloads(c: &mut Criterion) {
    for (name, overlap, errors) in [
        ("overload_recursive_protocol_disjoint", false, 0),
        ("overload_recursive_protocol_overlap", true, 18),
    ] {
        measure(c, name, recursive_protocol_overloads(18, overlap), errors);
    }
    measure(
        c,
        "overload_resolution_10x20",
        overload_resolution(10, 20),
        1,
    );
    measure(c, "overload_consistency_64", overload_consistency(64), 0);
    let mut group = c.benchmark_group("overload_shared_params");
    for (name, unknown_names, expected_errors) in
        [("well_typed_32", false, 0), ("unknown_names_32", true, 32)]
    {
        let code = Arc::new(FileContents::from_source(overload_shared_params(
            32,
            8,
            32,
            unknown_names,
        )));
        group.bench_function(
            name,
            checked(
                || {
                    assert_eq!(
                        check_module(code.dupe(), "bench", BENCH_FILE),
                        expected_errors,
                        "{name}"
                    )
                },
                || check_module(code.dupe(), "bench", BENCH_FILE),
            ),
        );
    }
    group.finish();
}

fn nested_generic_constructor(c: &mut Criterion) {
    for count in [3200, 6400] {
        let calls = "A(lambda x: None), ".repeat(count);
        measure(
            c,
            &format!("sibling_constructor_lambdas_{count}"),
            format!(
                r#"
from typing import Callable
class A[T]:
    def __init__(self, cb: Callable[[T], None]) -> None: ...
items: list[A[int]] = [{calls}]
"#,
            ),
            0,
        );
    }
    for count in [800, 1600] {
        let calls = "A(lambda x: None, value), ".repeat(count);
        measure(
            c,
            &format!("sibling_distributed_constructor_lambdas_{count}"),
            format!(
                r#"
from typing import Callable
class A[T]:
    def __init__(self, cb: Callable[[T], None], value: T) -> None: ...
def f(value: int | str) -> None:
    items: list[A[int] | A[str]] = [{calls}]
"#,
            ),
            0,
        );
    }
    measure(
        c,
        "nested_generic_constructor_soft_error_12",
        nested_generic_constructor_soft_error(12),
        1,
    );
    for (case, bad_level, hint) in [
        ("", None, "dict[str, Any]"),
        ("_wrong_leaf", Some(0), "dict[str, Any]"),
        ("_wrong_middle", Some(8), "dict[str, Any]"),
        ("_wrong_outer", None, "int"),
    ] {
        measure(
            c,
            &format!("nested_generic_dict_displays{case}_16"),
            nested_generic_dict_displays(16, bad_level, hint),
            usize::from(!case.is_empty()),
        );
    }
    for depth in [8, 12] {
        measure(
            c,
            &format!("nested_init_only_constructor_hints_{depth}"),
            nested_init_only_constructor_hints(depth, "str", false),
            0,
        );
    }
    for depth in [8, 12] {
        measure(
            c,
            &format!("nested_init_only_constructor_union_distribution_{depth}"),
            nested_init_only_constructor_hints(depth, "int | str", false),
            depth,
        );
    }
    // Nested argument distribution is disabled inside a constructor probe.
    for depth in [3, 4, 6, 8] {
        measure(
            c,
            &format!("nested_contextual_constructor_union_{depth}"),
            nested_init_only_constructor_hints(depth, "int | str", true),
            depth,
        );
    }
    for depth in [4, 6, 8] {
        measure(
            c,
            &format!("nested_rejected_constructor_union_{depth}"),
            nested_init_only_constructor_hints(depth, "int | str | bytes", false),
            depth,
        );
    }
}

fn nested_nongeneric_constructor(c: &mut Criterion) {
    measure(
        c,
        "nested_nongeneric_constructor_union_hint_5",
        nested_nongeneric_constructor_union_hint(5),
        0,
    );
}

/// Contextual typing: union hints tried member by member, nested contexts that multiply those
/// attempts, hinted attempts that fail and are inferred again without the hint, generic calls whose
/// return hint conflicts with their arguments, and ordinary code that uses hints everywhere.
fn contextual_typing(c: &mut Criterion) {
    let cases = [
        (
            "typed_dict_union_list_32x64",
            typed_dict_union_list(32, 64),
            0,
        ),
        (
            "nested_typed_dict_union_3x8",
            nested_typed_dict_union(3, 8),
            0,
        ),
        (
            "generic_call_union_hint_32x64",
            generic_call_union_hint(32, 64),
            0,
        ),
        // Hints of more than 32 members are not decomposed, so wider unions skip this path.
        (
            "lambda_callable_union_32x64",
            lambda_callable_union(32, 64),
            0,
        ),
        ("overload_union_hint_16x64", overload_union_hint(16, 64), 0),
        ("nested_json_literal_32", nested_json_literal(32), 0),
        (
            "nested_generic_calls_12",
            nested_generic_calls(12, "list[int]", "[1]", None),
            0,
        ),
        (
            "nested_generic_calls_union_hint_12",
            nested_generic_calls(12, "list[int] | list[str] | None", "[1]", None),
            0,
        ),
        (
            "nested_generic_calls_wrong_leaf_12",
            nested_generic_calls(12, "list[int]", "['a']", None),
            1,
        ),
        (
            "nested_generic_calls_wrong_middle_12",
            nested_generic_calls(12, "list[int]", "[1]", Some(6)),
            1,
        ),
        (
            "nested_generic_calls_wrong_outer_12",
            nested_generic_calls(12, "int", "[1]", None),
            1,
        ),
        ("nested_identity_calls_12", nested_identity_calls(12, ""), 0),
        (
            "nested_identity_calls_annotated_12",
            nested_identity_calls(12, ": int"),
            0,
        ),
        (
            "nested_overloaded_lambdas_4x4",
            nested_overloaded_lambdas(4, 4),
            0,
        ),
        // The innermost display is inferred once per combination of the three calls' candidates.
        (
            "nested_overloaded_display_new_16",
            nested_overloaded_display_new(16),
            0,
        ),
        (
            "nested_annotation_literal_14",
            nested_annotation_literal(14),
            0,
        ),
        ("nested_list_wrong_leaf_14", nested_list_wrong_leaf(14), 1),
        ("list_wrong_element_16x32", list_wrong_element(16, 32), 16),
        ("conflicting_return_hint_64", conflicting_return_hint(64), 0),
        (
            "everyday_contextual_module_32",
            everyday_contextual_module(32),
            0,
        ),
    ];
    for (name, source, expected_errors) in cases {
        measure(c, name, source, expected_errors);
    }
}

/// Measure value subscripts nested in each other's slices, and type arguments nested in each other.
fn nested_subscripts(c: &mut Criterion) {
    for depth in [8, 12] {
        let mut expr = String::from("i");
        let mut ty = String::from("int");
        for _ in 0..depth {
            expr = format!("xs[{expr}]");
            ty = format!("dict[str, {ty}]");
        }
        measure(
            c,
            &format!("nested_subscripts_{depth}"),
            format!("def f(xs: list[int], i: int) -> int:\n    return {expr}\n"),
            0,
        );
        measure(
            c,
            &format!("nested_type_arguments_{depth}"),
            format!("def f(x: {ty}) -> None: ...\n"),
            0,
        );
    }
}

/// Measure nested `getattr` arguments, including calls that retain builtin fallback typing.
fn nested_getattr(c: &mut Criterion) {
    for (attr, expected) in [("child", "C"), ("missing", "Any")] {
        for depth in [10, 20, 40] {
            for position in ["receiver", "default"] {
                let mut expr = String::from("c");
                for _ in 0..depth {
                    expr = if position == "receiver" {
                        format!("getattr({expr}, {attr:?})")
                    } else {
                        format!("getattr(c, {attr:?}, {expr})")
                    };
                }
                let expected = if position == "default" {
                    format!("{expected} | C")
                } else {
                    expected.to_owned()
                };
                measure(
                    c,
                    &format!("getattr_{attr}_{position}_{depth}"),
                    format!(
                        "from typing import Any, assert_type\nclass C:\n    child: \"C\"\ndef test(c: C) -> None:\n    assert_type({expr}, {expected})\n",
                    ),
                    0,
                );
            }
        }
    }
}

fn user_method_dispatch(c: &mut Criterion) {
    measure(c, "user_method_calls_256", user_method_calls(256), 0);
}

fn builtin_method_dispatch(c: &mut Criterion) {
    measure(c, "builtin_method_calls_256", builtin_method_calls(256), 0);
}

fn method_name_collision(c: &mut Criterion) {
    measure(
        c,
        "method_name_collision_calls_256",
        method_name_collision_calls(256),
        0,
    );
}

fn constructor_dispatch(c: &mut Criterion) {
    measure(c, "constructor_calls_256", constructor_calls(256), 0);
    for (name, argument) in [
        ("constructor_literal_arguments_256", "1"),
        ("constructor_factory_arguments_256", "make()"),
    ] {
        let calls = joined(256, "\n", |_| format!("k = K({argument})"));
        measure(
            c,
            name,
            format!(
                "class K:\n    def __init__(self, value: int) -> None: ...\ndef make() -> int: ...\n{calls}"
            ),
            0,
        );
    }
    let calls = joined(256, "\n", |i| format!("box{i}: Box[int] = Box(make())"));
    measure(
        c,
        "constructor_single_hint_factory_arguments_256",
        format!(
            "class Box[T]:\n    def __init__(self, value: T) -> None: ...\ndef make() -> int: ...\n{calls}"
        ),
        0,
    );
}

fn wide_signature_dispatch(c: &mut Criterion) {
    let function = |params: &str| format!("def foo({params}) -> int: ...");
    let generic = |params: &str| format!("def foo[T]({params}, last: T = ...) -> int: ...");
    let class = |params: &str| format!("class foo:\n    def __init__(self, {params}) -> None: ...");
    let mut group = c.benchmark_group("wide_signature_calls");
    for (level, error_level) in [
        ("valid", None),
        ("inner_error", Some(0)),
        ("middle_error", Some(1)),
        ("outer_error", Some(2)),
    ] {
        for (callee, source) in [
            (
                "function",
                wide_signature_calls(function, 16, 64, error_level),
            ),
            (
                "generic",
                wide_signature_calls(generic, 16, 64, error_level),
            ),
            ("class", wide_signature_calls(class, 16, 64, error_level)),
        ] {
            let code = Arc::new(FileContents::from_source(source));
            let expected_errors = if error_level.is_some() { 64 } else { 0 };
            group.bench_function(
                format!("{callee}_{level}"),
                checked(
                    || {
                        assert_eq!(
                            check_module(code.dupe(), "bench", BENCH_FILE),
                            expected_errors
                        )
                    },
                    || check_module(code.dupe(), "bench", BENCH_FILE),
                ),
            );
        }
    }
    group.finish();
}

fn wide_argument_dispatch(c: &mut Criterion) {
    for (name, errors, expected_errors) in [
        ("wide_argument_calls_valid", false, 0),
        ("wide_argument_calls_error", true, 512),
    ] {
        measure(
            c,
            name,
            wide_argument_calls(16, 256, errors),
            expected_errors,
        );
    }
}

fn return_inference(c: &mut Criterion) {
    measure(
        c,
        "return_inference_cycle_300",
        return_inference_cycle(300),
        0,
    );
}

fn numeric_library(c: &mut Criterion) {
    measure(
        c,
        "numeric_library_module_40",
        numeric_library_module(40),
        80,
    );
}

fn pandas_method_dispatch(c: &mut Criterion) {
    measure_module(
        c,
        "pandas_method_calls_256",
        pandas_method_calls(256),
        0,
        "pandas.core.frame",
        "pandas/core/frame.py",
    );
}

criterion_group!(
    benches,
    smoke,
    enum_members,
    enum_value_access,
    enum_exhaustiveness,
    disabled_open_match_exhaustiveness_check,
    protocol_mismatch,
    recursive_protocol,
    protocol_cache,
    type_parameter_defaults,
    union_narrowing,
    isinstance_narrowing,
    vararg_call,
    typevar_mapping,
    dict_from_pairs,
    anon_typed_dict,
    typed_dict_unions,
    overloads,
    nested_generic_constructor,
    nested_nongeneric_constructor,
    contextual_typing,
    nested_getattr,
    nested_subscripts,
    user_method_dispatch,
    builtin_method_dispatch,
    method_name_collision,
    constructor_dispatch,
    wide_signature_dispatch,
    wide_argument_dispatch,
    pandas_method_dispatch,
    return_inference,
    numeric_library,
    comment_heavy_module,
    annotation_heavy_module,
);
