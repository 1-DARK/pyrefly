/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use itertools::Itertools;
use lsp_types::DocumentHighlightKind;
use pretty_assertions::assert_eq;
use pyrefly_build::handle::Handle;
use ruff_text_size::TextSize;

use crate::state::state::State;
use crate::test::util::code_frame_of_source_at_range;
use crate::test::util::get_batched_lsp_operations_report;
use crate::test::util::get_batched_lsp_operations_report_allow_error;

fn get_test_report(state: &State, handle: &Handle, position: TextSize) -> String {
    let transaction = state.transaction();
    let module_info = transaction.get_module_info(handle).unwrap();
    let highlights = transaction
        .find_local_occurrences(handle, position)
        .into_iter()
        .map(|range| {
            let kind = match transaction.identifier_at(handle, range.start()) {
                Some(id) if id.context.is_write() => DocumentHighlightKind::Write,
                Some(_) => DocumentHighlightKind::Read,
                None => DocumentHighlightKind::Text,
            };
            format!(
                "{}:\n{}",
                match kind {
                    DocumentHighlightKind::Write => "DocumentHighlightKind::Write",
                    DocumentHighlightKind::Read => "DocumentHighlightKind::Read",
                    _ => "DocumentHighlightKind::Text",
                },
                code_frame_of_source_at_range(module_info.contents(), range)
            )
        })
        .join("\n");
    format!("Highlights:\n{highlights}")
}

#[test]
fn document_highlight_no_crash_on_match_without_case() {
    let code = r#"
class Reducer:
    def __init__(self, type: int) -> None:
        self.type = type

    def fit(self) -> None:
        match self.type:
            Reducer
#            ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert!(
        report.contains("Highlights:"),
        "Expected highlights in report, got:\n{report}",
    );
}

#[test]
fn document_highlight_repeated_parameter() {
    let code = r#"
def f(xy, xy):
#         ^
    xy = 1
    return xy
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
2 | def f(xy, xy):
              ^
Highlights:
DocumentHighlightKind::Write:
2 | def f(xy, xy):
          ^^
DocumentHighlightKind::Write:
2 | def f(xy, xy):
              ^^
DocumentHighlightKind::Write:
4 |     xy = 1
        ^^
DocumentHighlightKind::Read:
5 |     return xy
               ^^
"#
        .trim(),
        report.trim(),
    );
}

/// From a read of a parameter that a test assigns, the highlights are those of the pytest fixture that
/// the parameter requests.
#[test]
fn document_highlight_of_requested_pytest_fixture() {
    let code = r#"
import pytest

@pytest.fixture
def foo():
    return 1

def test_bar(foo):
    foo = foo + 1
    print(foo)
#         ^

def test_baz(foo):
    print(foo)
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
10 |     print(foo)
               ^
Highlights:
DocumentHighlightKind::Write:
5 | def foo():
        ^^^
DocumentHighlightKind::Write:
8 | def test_bar(foo):
                 ^^^
DocumentHighlightKind::Write:
9 |     foo = foo + 1
        ^^^
DocumentHighlightKind::Read:
9 |     foo = foo + 1
              ^^^
DocumentHighlightKind::Read:
10 |     print(foo)
               ^^^
DocumentHighlightKind::Write:
13 | def test_baz(foo):
                  ^^^
DocumentHighlightKind::Read:
14 |     print(foo)
               ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn document_highlight_includes_read_write_kind() {
    let code = r#"
x = 1
y = x
#   ^
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
3 | y = x
        ^
Highlights:
DocumentHighlightKind::Write:
2 | x = 1
    ^
DocumentHighlightKind::Read:
3 | y = x
        ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn document_highlight_constructor_call_uses_class_occurrences() {
    let code = r#"
class Foo:
    def __init__(self) -> None: ...

Foo()
# ^
Foo()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
5 | Foo()
      ^
Highlights:
DocumentHighlightKind::Write:
2 | class Foo:
          ^^^
DocumentHighlightKind::Read:
5 | Foo()
    ^^^
DocumentHighlightKind::Read:
7 | Foo()
    ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn document_highlight_dunder_init_excludes_constructor_calls() {
    let code = r#"
class Foo:
    def __init__(self) -> None: ...
    #   ^

Foo()
Foo().__init__()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
3 |     def __init__(self) -> None: ...
            ^
Highlights:
DocumentHighlightKind::Write:
3 |     def __init__(self) -> None: ...
            ^^^^^^^^
DocumentHighlightKind::Read:
7 | Foo().__init__()
          ^^^^^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn global_and_nonlocal_test() {
    let code = r#"
counter = 0
def inc():
    global counter
#          ^
    counter += 1
#   ^
def outer():
    total = 0
    def inner():
        nonlocal total
        total = total + 1
#       ^
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 |     global counter
               ^
Highlights:
DocumentHighlightKind::Write:
2 | counter = 0
    ^^^^^^^
DocumentHighlightKind::Read:
4 |     global counter
               ^^^^^^^
DocumentHighlightKind::Write:
6 |     counter += 1
        ^^^^^^^

6 |     counter += 1
        ^
Highlights:
DocumentHighlightKind::Write:
2 | counter = 0
    ^^^^^^^
DocumentHighlightKind::Read:
4 |     global counter
               ^^^^^^^
DocumentHighlightKind::Write:
6 |     counter += 1
        ^^^^^^^

12 |         total = total + 1
             ^
Highlights:
DocumentHighlightKind::Write:
9 |     total = 0
        ^^^^^
DocumentHighlightKind::Read:
11 |         nonlocal total
                      ^^^^^
DocumentHighlightKind::Write:
12 |         total = total + 1
             ^^^^^
DocumentHighlightKind::Read:
12 |         total = total + 1
                     ^^^^^
"#
        .trim(),
        report.trim(),
    );
}

/// Each `@overload` of a function is a write of the same symbol as its implementation.
#[test]
fn document_highlight_overloaded_function() {
    let code = r#"
from typing import overload
@overload
def g(x: int) -> int: ...
#   ^
@overload
def g(x: str) -> str: ...
def g(x):
#   ^
    return x
g(1)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 | def g(x: int) -> int: ...
        ^
Highlights:
DocumentHighlightKind::Write:
4 | def g(x: int) -> int: ...
        ^
DocumentHighlightKind::Write:
7 | def g(x: str) -> str: ...
        ^
DocumentHighlightKind::Write:
8 | def g(x):
        ^
DocumentHighlightKind::Read:
11 | g(1)
     ^

8 | def g(x):
        ^
Highlights:
DocumentHighlightKind::Write:
4 | def g(x: int) -> int: ...
        ^
DocumentHighlightKind::Write:
7 | def g(x: str) -> str: ...
        ^
DocumentHighlightKind::Write:
8 | def g(x):
        ^
DocumentHighlightKind::Read:
11 | g(1)
     ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn document_highlight_module() {
    let code = r#"
import foo
foo.x
# ^
"#;
    let report =
        get_batched_lsp_operations_report(&[("main", code), ("foo", "x = 1\n")], get_test_report);
    assert_eq!(
        r#"
# main.py
3 | foo.x
      ^
Highlights:
DocumentHighlightKind::Write:
2 | import foo
           ^^^
DocumentHighlightKind::Read:
3 | foo.x
    ^^^


# foo.py
"#
        .trim(),
        report.trim(),
    );
}
