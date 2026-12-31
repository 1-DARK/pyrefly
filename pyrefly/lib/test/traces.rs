/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Only the inference of an expression of the source records its traces. What the solver infers
//! internally, to narrow or to check, records none, even if it reports errors at an expression.

use pretty_assertions::assert_eq;
use pyrefly_types::types::Type;
use pyrefly_util::display::DisplayWithCtx;
use ruff_text_size::TextRange;

use crate::state::require::Require;
use crate::test::util::code_frame_of_source_at_range;
use crate::test::util::extract_ranges_for_test;
use crate::test::util::mk_multi_file_state;

/// What `code` records at the ranges that `ranges` picks, given all the ranges that have a trace.
/// `show` displays a range and what it records of each kind.
fn trace_report(
    code: &str,
    ranges: impl FnOnce(Vec<TextRange>) -> Vec<TextRange>,
    show: impl Fn(TextRange, [(&str, Option<String>); 4]) -> String,
) -> String {
    let (handles, state) = mk_multi_file_state(&[("main", code)], Require::Exports, true);
    let handle = handles.get("main").unwrap();
    let transaction = state.transaction();
    let answers = transaction.get_answers(handle).unwrap();
    let env = transaction.type_env(handle);
    let display = |ty: Option<Type>| ty.map(|ty| ty.display_with(&env).to_string());
    ranges(answers.traced_ranges())
        .into_iter()
        .map(|range| {
            show(
                range,
                [
                    ("type", display(answers.get_type_trace(range))),
                    (
                        "expected type",
                        display(answers.get_expected_type_trace(range)),
                    ),
                    ("callee", display(answers.get_chosen_overload_trace(range))),
                    (
                        "property getter",
                        display(answers.try_get_getter_for_range(range)),
                    ),
                ],
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What `code` records at each range that a `# ^^^` comment underlines.
fn marked_trace_report(code: &str) -> String {
    trace_report(
        code,
        |_| extract_ranges_for_test(code),
        |range, traces| {
            let mut report = code_frame_of_source_at_range(code, range) + "\n";
            for (kind, trace) in traces {
                report += &format!("{kind}: {}\n", trace.as_deref().unwrap_or("none"));
            }
            report
        },
    )
}

/// Everything that `code` records, in the order of the ranges.
fn full_trace_report(code: &str) -> String {
    trace_report(
        code,
        |traced| traced,
        |range, traces| {
            let mut report = format!("`{}`\n", &code[range]);
            for (kind, trace) in traces {
                if let Some(trace) = trace {
                    report += &format!("{kind}: {trace}\n");
                }
            }
            report
        },
    )
}

#[test]
fn test_narrowed_lookup_is_not_traced() {
    // To narrow `xs[0]`, the solver looks up the item of `xs`, at the range of the condition, or
    // of the whole statement for the code after it. The comparison calls `str.__eq__`, not
    // `list.__getitem__`, and the statement calls nothing.
    let code = r#"
def f(xs: list[str]) -> None:
    if xs[0] == "a": pass
#      ^^^^^^^^^^^^
#   ^^^^^^^^^^^^^^^^^^^^^
"#;
    assert_eq!(
        r#"
3 |     if xs[0] == "a": pass
           ^^^^^^^^^^^^
type: bool
expected type: object
callee: (self: str, value: object, /) -> bool
property getter: none

3 |     if xs[0] == "a": pass
        ^^^^^^^^^^^^^^^^^^^^^
type: none
expected type: none
callee: none
property getter: none
"#
        .trim_start(),
        marked_trace_report(code),
    );
}

#[test]
fn test_join_lookup_is_not_traced() {
    // The join after the `if` looks up the declared type of `d["a"]`, at an empty range because
    // the join has no position of its own.
    let code = r#"
def f(d: dict[str, object]):
    if callable(d["a"]): d["a"]
"#;
    assert_eq!(
        r#"
`dict`
type: type[dict]

`dict[str, object]`
type: type[dict[str, object]]

`str`
type: type[str]

`str, object`
type: tuple[type[str], type[object]]

`object`
type: type[object]

`callable`
type: (obj: object, /) -> TypeIs[(...) -> object]

`callable(d["a"])`
type: bool

`d`
type: dict[str, object]

`d["a"]`
type: object
expected type: object
callee: (self: dict[str, object], key: str, /) -> object

`"a"`
type: Literal['a']
expected type: str

`d`
type: dict[str, object]

`d["a"]`
type: (...) -> Unknown

`"a"`
type: Literal['a']
"#
        .trim_start(),
        full_trace_report(code),
    );
}

#[test]
fn test_implicit_return_check_is_not_traced() {
    // The check of the implicit return reports errors at the annotation.
    let code = r#"
def f() -> list[int]:
#          ^^^^^^^^^
    return [1]
#          ^^^
"#;
    assert_eq!(
        r#"
2 | def f() -> list[int]:
               ^^^^^^^^^
type: type[list[int]]
expected type: none
callee: none
property getter: none

4 |     return [1]
               ^^^
type: list[int]
expected type: list[int]
callee: none
property getter: none
"#
        .trim_start(),
        marked_trace_report(code),
    );
}

#[test]
fn test_unpacking_checks_are_not_traced() {
    // The check of each target reports errors at the range of all of them.
    let code = r#"
a: int
b: str
def f(t: tuple[int, str]) -> None:
    global a, b
    (a, b) = t
#   ^^^^^^
"#;
    assert_eq!(
        r#"
6 |     (a, b) = t
        ^^^^^^
type: none
expected type: none
callee: none
property getter: none
"#
        .trim_start(),
        marked_trace_report(code),
    );
}

#[test]
fn test_slice_read_in_parts_is_traced() {
    // Slicing a string literal reads only the bounds of the slice, `Literal` reads its arguments
    // without inferring them, and a type argument that is a call is not called. Each part of a
    // slice still has a type, as every expression does.
    let code = r#"
from typing import Literal
def f(x: int) -> type[int]: ...
x = "foo"[0:1]
y: Literal["bar", "baz"]
z = list[f(0)]  # pyrefly: ignore
"#;
    assert_eq!(
        r#"
`int`
type: type[int]

`type`
type: type[type]

`type[int]`
type: type[type[int]]

`int`
type: type[int]

`...`
type: EllipsisType

`"foo"`
type: Literal['foo']

`"foo"[0:1]`
type: Literal['f']

`0`
type: Literal[0]

`0:1`
type: slice[Literal[0], Literal[1], None]

`1`
type: Literal[1]

`Literal`
type: type[Literal]

`Literal["bar", "baz"]`
type: type[Literal['bar', 'baz']]

`"bar"`
type: Literal['bar']

`"bar", "baz"`
type: tuple[Literal['bar'], Literal['baz']]

`"baz"`
type: Literal['baz']

`list`
type: type[list]

`list[f(0)]`
type: type[list[Unknown]]

`f`
type: (x: int) -> type[int]

`f(0)`
type: Unknown

`0`
type: Literal[0]
expected type: int
"#
        .trim_start(),
        full_trace_report(code),
    );
}
