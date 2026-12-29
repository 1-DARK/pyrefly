/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Tests that count how many times each expression is inferred. Contextual typing re-infers an
//! expression under each hint it tries, so nesting can multiply the work. Exact counts make such
//! growth visible in an ordinary test, without measuring time.

use std::cell::RefCell;
use std::cmp::Reverse;

use pyrefly_python::module_name::ModuleName;
use pyrefly_util::thread_pool::ThreadCount;
use ruff_text_size::TextRange;
use starlark_map::small_map::SmallMap;
use starlark_map::small_set::SmallSet;

use crate::test::util::TestEnv;

/// The inferences recorded in the module under test.
#[derive(Default)]
struct Inferences {
    /// The number of times each expression was inferred, keyed by range.
    counts: SmallMap<TextRange, usize>,
    /// The ranges of expressions inferred as type forms.
    type_forms: SmallSet<TextRange>,
}

thread_local! {
    /// While `check_inference_counts` runs on this thread, the module it checks and the
    /// inferences recorded in that module.
    static INFERENCES: RefCell<Option<(ModuleName, Inferences)>> = const { RefCell::new(None) };
}

/// Records one inference of the expression at `range` in `module`, if `module` is under test.
pub(crate) fn record_inference(module: ModuleName, range: TextRange, type_form: bool) {
    INFERENCES.with_borrow_mut(|inferences| {
        if let Some((counted, inferences)) = inferences
            && *counted == module
        {
            *inferences.counts.entry(range).or_default() += 1;
            if type_form {
                inferences.type_forms.insert(range);
            }
        }
    });
}

/// Checks `code` as the module `main` and compares a report of its inferences with `expected`.
/// The report gives the total number of inferences, then each expression that was inferred more
/// than once, in source order, as `line:column count source`. It leaves out inferences inside a
/// type form, such as an annotation, to focus on the inference of values.
fn check_inference_counts(code: &str, expected: &str) {
    check_inference_counts_impl(code, false, expected);
}

/// Like `check_inference_counts`, but the report includes inferences inside type forms.
fn check_inference_counts_with_type_forms(code: &str, expected: &str) {
    check_inference_counts_impl(code, true, expected);
}

fn check_inference_counts_impl(code: &str, include_type_forms: bool, expected: &str) {
    let main = ModuleName::from_str("main");
    INFERENCES.set(Some((main, Inferences::default())));
    // Inline solving keeps all inference on this thread, where `record_inference` records it.
    let _ = TestEnv::one("main", code)
        .with_thread_count(ThreadCount::Inline)
        .to_state();
    let (_, inferences) = INFERENCES.take().expect("recording was enabled above");
    let counts = inferences
        .counts
        .iter()
        .filter(|(range, _)| {
            include_type_forms
                || !inferences
                    .type_forms
                    .iter()
                    .any(|type_form| type_form.contains_range(**range))
        })
        .collect::<Vec<_>>();
    let mut report = format!("total {}\n", counts.iter().map(|(_, n)| **n).sum::<usize>());
    let mut repeated = counts
        .into_iter()
        .filter(|(_, n)| **n > 1)
        .collect::<Vec<_>>();
    repeated.sort_by_key(|(range, _)| (range.start(), Reverse(range.end())));
    for (range, count) in repeated {
        let before = &code[..range.start().to_usize()];
        let line = before.matches('\n').count() + 1;
        let column = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
        let source = &code[*range];
        let source = source.find('\n').map_or(source, |i| &source[..i]);
        let source = if source.chars().count() > 40 {
            format!("{}...", source.chars().take(40).collect::<String>())
        } else {
            source.to_owned()
        };
        report.push_str(&format!("{line}:{column} {count} {source}\n"));
    }
    assert_eq!(
        expected.trim(),
        report.trim(),
        "inference counts changed; the new report is:\n{report}"
    );
}

#[test]
fn test_nested_generic_identity() {
    check_inference_counts(
        r#"
def ident[T](x: T) -> T: ...
ident(ident(ident(ident(ident(1)))))
"#,
        r#"
total 49
3:13 2 ident(ident(ident(1)))
3:13 2 ident
3:19 4 ident(ident(1))
3:19 4 ident
3:25 8 ident(1)
3:25 8 ident
3:31 16 1
"#,
    );
}

#[test]
fn test_nested_generic_identity_annotated() {
    check_inference_counts(
        r#"
def ident[T](x: T) -> T: ...
x: int = ident(ident(ident(ident(ident(1)))))
"#,
        r#"
total 95
3:16 2 ident(ident(ident(ident(1))))
3:16 2 ident
3:22 4 ident(ident(ident(1)))
3:22 4 ident
3:28 8 ident(ident(1))
3:28 8 ident
3:34 16 ident(1)
3:34 16 ident
3:40 32 1
"#,
    );
}

#[test]
fn test_nested_generic_lists_union_hint() {
    check_inference_counts(
        r#"
def wrap[T](x: T) -> list[T]: ...
x: list[list[list[list[int]]]] | list[list[list[list[str]]]] = wrap(wrap(wrap(wrap(1))))
"#,
        r#"
total 47
3:69 2 wrap(wrap(wrap(1)))
3:69 2 wrap
3:74 4 wrap(wrap(1))
3:74 4 wrap
3:79 8 wrap(1)
3:79 8 wrap
3:84 16 1
"#,
    );
}

// No member accepts the leaf, so every member's field is checked at every level.
#[test]
fn test_nested_typed_dict_union() {
    check_inference_counts(
        r#"
from typing import TypedDict
class A(TypedDict):
    v: "A | B | C | int"
class B(TypedDict):
    v: "A | B | C | int"
class C(TypedDict):
    v: "A | B | C | int"
x: A | B | C = {"v": {"v": {"v": {"v": "a"}}}}
"#,
        r#"
total 373
9:17 4 "v"
9:22 5 {"v": {"v": {"v": "a"}}}
9:23 14 "v"
9:28 15 {"v": {"v": "a"}}
9:29 42 "v"
9:34 43 {"v": "a"}
9:35 124 "v"
9:40 125 "a"
"#,
    );
}

// Only the last member accepts each dict, after its shared field has been checked.
#[test]
fn test_nested_typed_dict_union_last_member() {
    check_inference_counts(
        r#"
from typing import TypedDict
class A(TypedDict):
    v: "A | B | C | None"
    w: int
class B(TypedDict):
    v: "A | B | C | None"
    w: str
class C(TypedDict):
    v: "A | B | C | None"
    w: bytes
x: A | B | C = {"v": {"v": {"v": {"v": None, "w": b""}, "w": b""}, "w": b""}, "w": b""}
"#,
        r#"
total 513
12:17 3 "v"
12:22 4 {"v": {"v": {"v": None, "w": b""}, "w": ...
12:23 10 "v"
12:28 11 {"v": {"v": None, "w": b""}, "w": b""}
12:29 29 "v"
12:34 30 {"v": None, "w": b""}
12:35 84 "v"
12:40 85 None
12:46 84 "w"
12:51 85 b""
12:57 29 "w"
12:62 30 b""
12:68 10 "w"
12:73 11 b""
12:79 3 "w"
12:84 4 b""
"#,
    );
}

#[test]
fn test_list_of_typed_dict_union() {
    check_inference_counts(
        r#"
from typing import TypedDict
class A(TypedDict):
    a: int
class B(TypedDict):
    b: int
class C(TypedDict):
    c: int
xs: list[A | B | C] = [{"c": 1}, {"c": 2}, {"c": 3}]
"#,
        r#"
total 16
9:25 3 "c"
9:35 3 "c"
9:45 3 "c"
"#,
    );
}

#[test]
fn test_nested_lists_wrong_leaf() {
    check_inference_counts(
        r#"
x: list[list[list[list[list[int]]]]] = [[[[[1, "a"]]]]]
"#,
        r#"
total 27
2:41 2 [[[[1, "a"]]]]
2:42 3 [[[1, "a"]]]
2:43 4 [[1, "a"]]
2:44 5 [1, "a"]
2:45 6 1
2:48 6 "a"
"#,
    );
}

#[test]
fn test_generic_call_conflicting_return_hint() {
    check_inference_counts(
        r#"
def first[T](xs: list[T]) -> T: ...
ints: list[int] = [1]
x: object = first(ints)
y: str = first([1])
"#,
        r#"
total 14
4:19 2 ints
5:16 2 [1]
5:17 3 1
"#,
    );
}

#[test]
fn test_lambda_union_of_callables() {
    check_inference_counts(
        r#"
from typing import Callable
f: Callable[[int], int] | Callable[[str], str] | Callable[[bytes], bytes] = lambda v: v
"#,
        r#"
total 6
3:77 3 lambda v: v
3:87 3 v
"#,
    );
}

#[test]
fn test_nested_overloaded_calls_with_displays() {
    check_inference_counts(
        r#"
from typing import overload
@overload
def f(x: list[int]) -> int: ...
@overload
def f(x: list[str]) -> str: ...
def f(x): ...
f([f([f(["a"])])])
"#,
        r#"
total 49
8:6 3 [f(["a"])]
8:7 4 f(["a"])
8:7 4 f
8:9 12 ["a"]
8:10 16 "a"
"#,
    );
}

#[test]
fn test_nested_constructors_union_hint() {
    check_inference_counts(
        r#"
class Box[T]:
    def __init__(self, x: T) -> None: ...
x: Box[Box[Box[int]]] | Box[Box[Box[str]]] = Box(Box(Box(1)))
"#,
        r#"
total 8
"#,
    );
}

// A bare name or attribute annotation is inferred once, both to check for a bare qualifier such
// as `Final` and as the annotated type.
#[test]
fn test_annotations() {
    check_inference_counts_with_type_forms(
        r#"
import typing
from typing import Annotated, ClassVar, Final
x: int = 1
y: typing.Any = 1
z: Final = 1
a: list[int] = []
b: Final[int] = 1
c: Annotated[int, 1] = 1
d: typing.Optional[int] = None
class C:
    e: ClassVar[Final[int]] = 1
"#,
        r#"
total 27
"#,
    );
}

#[test]
fn test_param_spec_annotations() {
    check_inference_counts_with_type_forms(
        r#"
from typing import Callable, ParamSpec
P = ParamSpec("P")
def f(g: Callable[P, int], *args: P.args, **kwargs: P.kwargs) -> int: ...
"#,
        // The arguments of `Callable` are inferred twice, and `P.args` and `P.kwargs` infer `P`
        // once more to look for a `ParamSpec`.
        r#"
total 16
4:19 2 P
4:22 2 int
4:35 2 P
4:53 2 P
"#,
    );
}

// A value subscript without facets infers its slice once, rather than once more to look for a
// literal TypedDict key.
#[test]
fn test_nested_subscripts() {
    check_inference_counts(
        r#"
def f(xs: list[int], i: int):
    xs[xs[xs[xs[i]]]]
"#,
        r#"
total 9
"#,
    );
}
