/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fs;
use std::slice;

use itertools::Itertools;
use pretty_assertions::assert_eq;
use pyrefly_build::handle::Handle;
use pyrefly_python::module::TextRangeWithModule;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;
use starlark_map::small_map::SmallMap;
use tempfile::TempDir;

use crate::state::lsp::FindPreference;
use crate::state::lsp::ImportBehavior;
use crate::state::lsp::OverriddenMembers;
use crate::state::lsp::ReferenceOptions;
use crate::state::require::Require;
use crate::state::state::State;
use crate::test::util::TestEnv;
use crate::test::util::code_frame_of_source_at_range;
use crate::test::util::extract_cursors_for_test;
use crate::test::util::get_batched_lsp_operations_report;
use crate::test::util::get_batched_lsp_operations_report_allow_error;
use crate::test::util::mk_multi_file_state;
use crate::test::util::shape_extensions_env;

fn get_test_report(
    state: &State,
    handle: &Handle,
    position: TextSize,
    include_declaration: bool,
) -> String {
    let transaction = state.transaction();
    let ranges = transaction.find_local_references(
        handle,
        position,
        ReferenceOptions::all(include_declaration),
    );
    let module_info = transaction.get_module_info(handle).unwrap();
    format!(
        "References:\n{}",
        ranges
            .into_iter()
            .map(|range| code_frame_of_source_at_range(module_info.contents(), range))
            .join("\n")
    )
}

#[test]
fn no_references_test() {
    let code = r#"
1234567
# ^

"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | 1234567
      ^
References:
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn nonlocal_write_in_class_body_test() {
    let code = r#"
def f():
    x = 1
    class C:
        nonlocal x
        x = 2
    print(x)
#         ^
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
7 |     print(x)
              ^
References:
3 |     x = 1
        ^
5 |         nonlocal x
                     ^
6 |         x = 2
            ^
7 |     print(x)
              ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn basic_variables_test() {
    let code = r#"
foo = 3
# ^
foo + 4 + foo
#          ^

def ff():
  foo = 4
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | foo = 3
      ^
References:
2 | foo = 3
    ^^^
4 | foo + 4 + foo
    ^^^
4 | foo + 4 + foo
              ^^^

4 | foo + 4 + foo
               ^
References:
2 | foo = 3
    ^^^
4 | foo + 4 + foo
    ^^^
4 | foo + 4 + foo
              ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn dunder_all_entries_are_symbol_references() {
    let code = r#"
foo = 1
# ^
__all__ = ["foo"]
#            ^
__all__.remove("foo")
#                ^
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | foo = 1
      ^
References:
2 | foo = 1
    ^^^
4 | __all__ = ["foo"]
                ^^^
6 | __all__.remove("foo")
                    ^^^

4 | __all__ = ["foo"]
                 ^
References:
2 | foo = 1
    ^^^
4 | __all__ = ["foo"]
                ^^^
6 | __all__.remove("foo")
                    ^^^

6 | __all__.remove("foo")
                     ^
References:
2 | foo = 1
    ^^^
4 | __all__ = ["foo"]
                ^^^
6 | __all__.remove("foo")
                    ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn dunder_all_references_use_string_contents() {
    let code = r#"
foo = 1
# ^
__all__ = ["foo", r"foo", """foo"""]
__all__.append("foo")
__all__.extend(["foo"])
__all__.remove("foo")
other = "foo"
def f():
    foo = 2
    return foo
"#;
    get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        let transaction = state.transaction();
        let module = transaction.get_module_info(handle).unwrap();
        for include_declaration in [false, true] {
            let references = transaction.find_local_references(
                handle,
                position,
                ReferenceOptions::all(include_declaration),
            );
            let expected_lines = if include_declaration {
                vec![1, 3, 3, 3, 4, 5, 6]
            } else {
                vec![3, 3, 3, 4, 5, 6]
            };
            assert_eq!(
                references
                    .iter()
                    .map(|range| module.to_lsp_range(*range).start.line)
                    .collect::<Vec<_>>(),
                expected_lines,
            );
            for range in references {
                assert_eq!(module.code_at(range), "foo");
            }
        }
        String::new()
    });
}

#[test]
fn dunder_all_references_respect_import_aliases() {
    let code = r#"
from lib import foo as alias
#                      ^
from other import foo
#                 ^
__all__ = ["alias", "foo"]
alias
foo
text = "foo"
"#;
    get_batched_lsp_operations_report(
        &[("main", code), ("lib", "foo = 1\n"), ("other", "foo = 2\n")],
        |state, handle, position| {
            let transaction = state.transaction();
            let module = transaction.get_module_info(handle).unwrap();
            let references =
                transaction.find_local_references(handle, position, ReferenceOptions::all(true));
            let lines = references
                .iter()
                .map(|range| module.to_lsp_range(*range).start.line)
                .collect::<Vec<_>>();
            let expected_name = if module.to_lsp_position(position).line == 1 {
                assert_eq!(lines, vec![1, 5, 6]);
                "alias"
            } else {
                assert_eq!(lines, vec![3, 5, 7]);
                "foo"
            };
            for range in references {
                assert_eq!(module.code_at(range), expected_name);
            }
            String::new()
        },
    );
}

#[test]
fn dunder_slots_entries_are_attribute_references() {
    let code = r#"
class C:
    __slots__ = ("foo",)
#                  ^

    def __init__(self) -> None:
        self.foo = 1
#            ^

    def get(self) -> int:
        return self.foo
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 |     __slots__ = ("foo",)
                       ^
References:
3 |     __slots__ = ("foo",)
                      ^^^
7 |         self.foo = 1
                 ^^^
11 |         return self.foo
                         ^^^

7 |         self.foo = 1
                 ^
References:
3 |     __slots__ = ("foo",)
                      ^^^
7 |         self.foo = 1
                 ^^^
11 |         return self.foo
                         ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn dunder_slots_references_use_string_contents() {
    for name in ["foo", "café", "变量"] {
        for assignment in [
            "__slots__ = \"foo\"",
            "__slots__ = (\"foo\",)",
            "__slots__ = [r'foo']",
            "__slots__ = {\"foo\": \"Field documentation.\"}",
            "__slots__: tuple[str, ...] = (\"\"\"foo\"\"\",)",
        ] {
            let assignment = assignment.replace("foo", name);
            let code = format!(
                "class C:\n    {assignment}\n    {name}: int\n    def read(self) -> int:\n        return self.{name}\n    text = \"{name}\"\n"
            );
            let (state, handle) = TestEnv::one("main", &code).to_state();
            let handle = handle("main");
            let transaction = state.transaction();
            let module = transaction.get_module_info(&handle).unwrap();
            for position in [
                code.find(name).unwrap(),
                code.find(&format!("self.{name}")).unwrap() + "self.".len(),
            ] {
                for include_declaration in [false, true] {
                    let references = transaction.find_local_references(
                        &handle,
                        TextSize::try_from(position).unwrap(),
                        ReferenceOptions::all(include_declaration),
                    );
                    let expected_lines = if include_declaration {
                        vec![1, 2, 4]
                    } else {
                        vec![1, 4]
                    };
                    assert_eq!(
                        references
                            .iter()
                            .map(|range| module.to_lsp_range(*range).start.line)
                            .collect::<Vec<_>>(),
                        expected_lines,
                        "code: {code}",
                    );
                    for range in references {
                        assert_eq!(module.code_at(range), name);
                    }
                }
            }
        }
    }
}

#[test]
fn dunder_slots_references_respect_class_identity() {
    let code = r#"
class C:
    __slots__ = {"foo": "foo"}
    text = "foo"
    def __init__(self) -> None:
        __slots__ = ("foo",)
        self.foo = 1
    def read(self) -> int:
        return self.foo

    class Inner:
        __slots__ = ("foo",)
        foo: str

class Other:
    __slots__ = ("foo",)
    foo: str
"#;
    let (state, handle) = TestEnv::one("main", code).to_state();
    let handle = handle("main");
    let expected = [
        code.find("\"foo\"").unwrap() + 1,
        code.find("self.foo").unwrap() + "self.".len(),
        code.rfind("self.foo").unwrap() + "self.".len(),
    ]
    .into_iter()
    .map(|start| TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of("foo")))
    .collect::<Vec<_>>();
    for range in &expected {
        assert_eq!(
            state.transaction().find_local_references(
                &handle,
                range.start(),
                ReferenceOptions::all(true),
            ),
            expected,
        );
    }
}

#[test]
fn dunder_slots_global_references_in_indexed_files() {
    let root = TempDir::new().unwrap();
    let mut env = TestEnv::new()
        .with_default_require_level(Require::Indexing)
        .with_run_require(Require::Indexing);
    let base = "class Base:\n    foo: int\n";
    for (name, code) in [
        ("base", base),
        (
            "child",
            "from base import Base\nclass Child(Base):\n    __slots__ = (\"foo\",)\n",
        ),
        (
            "unrelated",
            "from base import Base\nclass Other:\n    __slots__ = (\"foo\",)\n    foo: str\n",
        ),
        ("plain", "from base import Base\nclass Plain(Base): pass\n"),
    ] {
        let path = root.path().join(format!("{name}.py"));
        fs::write(&path, code).unwrap();
        env.add_real_path(name, path);
    }
    let (state, handle) = env.to_state();
    let base_handle = handle("base");
    let child_handle = handle("child");
    let mut transaction = state.transaction();
    assert!(transaction.get_ast(&child_handle).is_none());
    assert!(transaction.get_answers(&child_handle).is_none());
    transaction.run(slice::from_ref(&base_handle), Require::Everything, None);
    let definitions = transaction
        .find_definition(
            &base_handle,
            TextSize::try_from(base.find("foo").unwrap()).unwrap(),
            FindPreference::default(),
        )
        .unwrap();
    let definition = definitions.first();
    let mut references = transaction
        .find_global_references_from_definition(
            *base_handle.sys_info(),
            definition.metadata.clone(),
            TextRangeWithModule::new(definition.module.clone(), definition.definition_range),
            ReferenceOptions::all(true),
        )
        .unwrap()
        .into_iter()
        .map(|(module, ranges)| {
            for range in &ranges {
                assert_eq!(module.code_at(*range), "foo");
            }
            (module.name().to_string(), ranges.len())
        })
        .collect::<Vec<_>>();
    references.sort();
    assert_eq!(
        references,
        vec![("base".to_owned(), 1), ("child".to_owned(), 1)]
    );
    for name in ["child", "unrelated", "plain"] {
        assert!(transaction.get_ast(&handle(name)).is_none());
        assert!(transaction.get_answers(&handle(name)).is_none());
    }
}

#[test]
fn references_to_aliased_submodule_stop_at_import() {
    let main = r#"
from xxx import yyy as zzz
#                      ^

zzz.f()
"#;
    let report = get_batched_lsp_operations_report(
        &[("main", main), ("xxx", ""), ("xxx.yyy", "def f(): ...\n")],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
2 | from xxx import yyy as zzz
                           ^
References:
2 | from xxx import yyy as zzz
                           ^^^
5 | zzz.f()
    ^^^


# xxx.py

# xxx.yyy.py
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn references_to_aliased_module_stop_at_import() {
    let main = r#"
import xxx.yyy as zzz
#                 ^

zzz.f()
"#;
    let report = get_batched_lsp_operations_report(
        &[("main", main), ("xxx", ""), ("xxx.yyy", "def f(): ...\n")],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
2 | import xxx.yyy as zzz
                      ^
References:
2 | import xxx.yyy as zzz
                      ^^^
5 | zzz.f()
    ^^^


# xxx.py

# xxx.yyy.py
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn references_to_module_alias_after_submodule_imports() {
    // Each `import xxx.yyy` rebinds `zzz`, so the use at the end is a hundred rebindings
    // away from the alias.
    let main = format!(
        "\nimport xxx as zzz\n#             ^\n{}zzz.yyy.f()\n# ^\n",
        "import xxx.yyy\n".repeat(100)
    );
    let report = get_batched_lsp_operations_report(
        &[("main", &main), ("xxx", ""), ("xxx.yyy", "def f(): ...\n")],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
2 | import xxx as zzz
                  ^
References:
2 | import xxx as zzz
                  ^^^
104 | zzz.yyy.f()
      ^^^

104 | zzz.yyy.f()
        ^
References:
2 | import xxx as zzz
                  ^^^
104 | zzz.yyy.f()
      ^^^


# xxx.py

# xxx.yyy.py
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn references_to_module_alias_in_function() {
    let main = r#"
import xxx as zzz
#             ^
import xxx.yyy

def g():
    zzz.yyy.f()
#   ^
"#;
    let report = get_batched_lsp_operations_report(
        &[("main", main), ("xxx", ""), ("xxx.yyy", "def f(): ...\n")],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
2 | import xxx as zzz
                  ^
References:
2 | import xxx as zzz
                  ^^^
7 |     zzz.yyy.f()
        ^^^

7 |     zzz.yyy.f()
        ^
References:
2 | import xxx as zzz
                  ^^^
7 |     zzz.yyy.f()
        ^^^


# xxx.py

# xxx.yyy.py
"#
        .trim(),
        report.trim(),
    );
}

/// A keyword refers to the parameter of the function, also if an import gives the function another name.
#[test]
fn references_from_a_keyword_of_a_function_imported_under_another_name() {
    let main = r#"
from lib import foo as bar
bar(x=1)
#   ^
bar(x=2)
"#;
    let report = get_batched_lsp_operations_report(
        &[("main", main), ("lib", "def foo(x): ...\n")],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
3 | bar(x=1)
        ^
References:
3 | bar(x=1)
        ^
5 | bar(x=2)
        ^


# lib.py
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn pytest_fixture_references_include_injected_parameters() {
    let code = r#"
import pytest  # type: ignore

@pytest.fixture
def data():
#   ^
    return 1

def test_data(data):
    assert data == 1
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
5 | def data():
        ^
References:
5 | def data():
        ^^^^
9 | def test_data(data):
                  ^^^^
10 |     assert data == 1
                ^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn basic_attribute_test() {
    let code = r#"
class MyClass:
  x = 5
MyClass().x
#         ^
c = MyClass()
c.x
# ^

class AnotherClass:
  x = 5
AnotherClass().x
#              ^

class ExtendsBase(MyClass):
  pass

ExtendsBase().x
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
4 | MyClass().x
              ^
References:
3 |   x = 5
      ^
4 | MyClass().x
              ^
7 | c.x
      ^
18 | ExtendsBase().x
                   ^

7 | c.x
      ^
References:
3 |   x = 5
      ^
4 | MyClass().x
              ^
7 | c.x
      ^
18 | ExtendsBase().x
                   ^

12 | AnotherClass().x
                    ^
References:
11 |   x = 5
       ^
12 | AnotherClass().x
                    ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn attribute_reference_triggered_from_attribute_definition_test() {
    let code = r#"
class MyClass:
    attribute = 5
#    ^

    def method(self) -> None:
        self.attribute


obj = MyClass()
print(obj.attribute)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 |     attribute = 5
         ^
References:
3 |     attribute = 5
        ^^^^^^^^^
7 |         self.attribute
                 ^^^^^^^^^
11 | print(obj.attribute)
               ^^^^^^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn synthetic_reference_regression_test() {
    let code = r#"
foo = 3
# ^
try:
  int("1")
except Exception:
  foo
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | foo = 3
      ^
References:
2 | foo = 3
    ^^^
7 |   foo
      ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn dunder_init() {
    let code = r#"
class Foo:
    def __init__(self): ...
    #   ^
    
Foo()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 |     def __init__(self): ...
            ^
References:
3 |     def __init__(self): ...
            ^^^^^^^^
6 | Foo()
    ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn narrowing() {
    let code = r#"
xyz = "test"
# ^
if isinstance(xyz, int):
    print(xyz)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | xyz = "test"
      ^
References:
2 | xyz = "test"
    ^^^
4 | if isinstance(xyz, int):
                  ^^^
5 |     print(xyz)
              ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn method() {
    let code = r#"
class C:
    def f(self) -> str:
    #   ^
        ...

    def g(self) -> str:
        return self.f()
        #           ^
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 |     def f(self) -> str:
            ^
References:
3 |     def f(self) -> str:
            ^
8 |         return self.f()
                        ^

8 |         return self.f()
                        ^
References:
3 |     def f(self) -> str:
            ^
8 |         return self.f()
                        ^
"#
        .trim(),
        report.trim(),
    );
}

// todo(kylei): reference on parent method should find child method
#[test]
fn child_method() {
    let code = r#"
class C:
    def f(self) -> str: ...
    #   ^

class Concrete(C):
    def f(self) -> str:
        return "test"
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 |     def f(self) -> str: ...
            ^
References:
3 |     def f(self) -> str: ...
            ^
"#
        .trim(),
        report.trim(),
    );
}

// todo(kylei): reference on child method should find parent method
#[test]
fn parent_method() {
    let code = r#"
class C:
    def f(self) -> str: ...
    
class Concrete(C):
    def f(self) -> str:
    #   ^
        return "test"
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
6 |     def f(self) -> str:
            ^
References:
6 |     def f(self) -> str:
            ^
"#
        .trim(),
        report.trim(),
    );
}

// todo(kylei): reference on child method should find parent + other child methods
#[test]
fn sibling_method() {
    let code = r#"
class C:
    def f(self) -> str: ...
    
class Concrete(C):
    def f(self) -> str:
    #   ^
        return "test"

class Concrete2(C):
    def f(self) -> str:
        return "test"

"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
6 |     def f(self) -> str:
            ^
References:
6 |     def f(self) -> str:
            ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn reassigned_local() {
    let code = r#"
xy = 5
#^
xy = xy + 1
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | xy = 5
     ^
References:
2 | xy = 5
    ^^
4 | xy = xy + 1
    ^^
4 | xy = xy + 1
         ^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn repeated_parameter() {
    let code = r#"
def f(xy, xy):
#         ^
    xy = 1
    return xy
"#;
    let report = get_batched_lsp_operations_report_allow_error(
        &[("main", code)],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
2 | def f(xy, xy):
              ^
References:
2 | def f(xy, xy):
          ^^
2 | def f(xy, xy):
              ^^
4 |     xy = 1
        ^^
5 |     return xy
               ^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn include_declaration() {
    let code = r#"
xy = 1
#^
xy + xy
"#;
    let with_declaration =
        get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
            get_test_report(state, handle, position, true)
        });
    assert_eq!(
        r#"
# main.py
2 | xy = 1
     ^
References:
2 | xy = 1
    ^^
4 | xy + xy
    ^^
4 | xy + xy
         ^^
"#
        .trim(),
        with_declaration.trim(),
    );

    let without_declaration =
        get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
            get_test_report(state, handle, position, false)
        });
    assert_eq!(
        r#"
# main.py
2 | xy = 1
     ^
References:
4 | xy + xy
    ^^
4 | xy + xy
         ^^
"#
        .trim(),
        without_declaration.trim(),
    );
}

#[test]
fn references_inside_quoted_annotations() {
    let code = r#"
from typing import Literal

class Model: ...
#       ^
a: "Model"
#   ^
b: "dict[str, list[Model]]"
c: list["Model"]
d: Literal["Model"]
e = "Model"
f: "\x6cist[Model]"
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
4 | class Model: ...
            ^
References:
4 | class Model: ...
          ^^^^^
6 | a: "Model"
        ^^^^^
8 | b: "dict[str, list[Model]]"
                       ^^^^^
9 | c: list["Model"]
             ^^^^^

6 | a: "Model"
        ^
References:
4 | class Model: ...
          ^^^^^
6 | a: "Model"
        ^^^^^
8 | b: "dict[str, list[Model]]"
                       ^^^^^
9 | c: list["Model"]
             ^^^^^
"#
        .trim(),
        report.trim(),
    );
}

// Python applies NFKC normalization to identifiers, so a name spelled in full-width letters is the
// same name wherever it is read. The report's cursor marks take one byte per character, so this test
// looks up the references at an offset.
#[test]
fn references_to_identifier_spelled_with_full_width_letters() {
    let code = "\nｗｉｄｔｈ = 1\nprint(ｗｉｄｔｈ)\n";
    let (handles, state) = mk_multi_file_state(&[("main", code)], Require::Exports, true);
    let handle = handles.get("main").unwrap();
    let transaction = state.transaction();
    let module = transaction.get_module_info(handle).unwrap();
    let references: Vec<String> = transaction
        .find_local_references(
            handle,
            TextSize::try_from(code.find("ｗｉｄｔｈ").unwrap()).unwrap(),
            ReferenceOptions::all(true),
        )
        .into_iter()
        .map(|range| module.display_pos(range.start()).to_string())
        .collect();
    assert_eq!(references, ["2:1", "3:7"]);
}

// An import of a name from its own module resolves to the name's definition, also when it spells the
// name with characters that Python normalizes.
#[test]
fn references_through_import_spelled_with_full_width_letters() {
    let report = reference_modes(&[(
        "main",
        "def width(): ...\n#   ^\ndef foo():\n    from main import ｗｉｄｔｈ\n    ｗｉｄｔｈ\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 1:5, 5:5
without reassignments: 1:5, 5:5
highlights: 1:5, 5:5
"#
        .trim(),
        "{report}"
    );
}

// The target of a comprehension can be an item of a variable, which reads the variable.
#[test]
fn references_include_base_of_item_target_in_comprehension() {
    let code = r#"
foo = [0]
# ^
bar = [1 for foo[0] in [2, 3]]
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | foo = [0]
      ^
References:
2 | foo = [0]
    ^^^
4 | bar = [1 for foo[0] in [2, 3]]
                 ^^^
"#
        .trim(),
        report.trim(),
    );
}

// A class body's `nonlocal __class__` assigns the implicit `__class__` of the enclosing method, so
// the reads of that `__class__` are references of the assignment.
#[test]
fn references_to_nonlocal_class_cell_assignment() {
    let code = r#"
class Foo:
    def bar(self) -> None:
        class Baz:
            x = __class__
        class Qux:
            nonlocal __class__
            __class__ = 42
#           ^
        print(__class__)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
8 |             __class__ = 42
                ^
References:
3 |     def bar(self) -> None:
        ^
5 |             x = __class__
                    ^^^^^^^^^
7 |             nonlocal __class__
                         ^^^^^^^^^
8 |             __class__ = 42
                ^^^^^^^^^
10 |         print(__class__)
                   ^^^^^^^^^
"#
        .trim(),
        report.trim(),
    );
}

// A string with an escape sequence, or one made of several parts, is parsed as a type without the
// source ranges of its names, so they are not references.
#[test]
fn references_leave_out_names_in_strings_with_escapes() {
    let code = r#"
class Foo: ...
#     ^
x: "Foo"
y: "\x46oo"
z: "list[Fo\x6f]"
w: "Fo" "o"
v: "list[" "Foo]"
"#;
    let report = get_batched_lsp_operations_report_allow_error(
        &[("main", code)],
        |state, handle, position| get_test_report(state, handle, position, true),
    );
    assert_eq!(
        r#"
# main.py
2 | class Foo: ...
          ^
References:
2 | class Foo: ...
          ^^^
4 | x: "Foo"
        ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn references_to_normalized_identifier() {
    // Python applies NFKC normalization to identifiers, so `𝒞` and `C` are the same name.
    let code = r#"
CCC = 1
# ^
print(𝒞𝒞𝒞)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
2 | CCC = 1
      ^
References:
2 | CCC = 1
    ^^^
4 | print(𝒞𝒞𝒞)
          ^^^
"#
        .trim(),
        report.trim(),
    );
}

/// Finds references across modules with the options of the find-references request.
fn get_global_test_report(state: &State, handle: &Handle, position: TextSize) -> String {
    let mut transaction = state.transaction();
    let definition = transaction
        .find_definition(handle, position, FindPreference::default())
        .unwrap()
        .into_vec()
        .remove(0);
    let references = transaction
        .find_global_references_from_definition(
            *handle.sys_info(),
            definition.metadata,
            TextRangeWithModule::new(definition.module, definition.definition_range),
            ReferenceOptions {
                overridden_members: OverriddenMembers::IncludeReferences,
                ..ReferenceOptions::all(false)
            },
        )
        .unwrap();
    format!(
        "References:\n{}",
        references
            .into_iter()
            .flat_map(|(module, ranges)| {
                ranges
                    .into_iter()
                    .map(|range| code_frame_of_source_at_range(module.contents(), range))
                    .collect::<Vec<_>>()
            })
            .join("\n")
    )
}

// A call through an overridden method may dispatch to the override, so it is a reference.
#[test]
fn overridden_method_calls() {
    let code = r#"
class Base:
    def f(self) -> None: ...

class Child(Base):
    def f(self) -> None: ...
    #   ^

def base_call(x: Base) -> None:
    x.f()

def child_call(x: Child) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_global_test_report(state, handle, position)
    });
    assert_eq!(
        r#"
# main.py
6 |     def f(self) -> None: ...
            ^
References:
3 |     def f(self) -> None: ...
            ^
10 |     x.f()
           ^
13 |     x.f()
           ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn overridden_attribute_reads() {
    let code = r#"
class Base:
    x: int = 0

class Child(Base):
    x: int = 1
#   ^

def read(b: Base) -> int:
    return b.x
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_global_test_report(state, handle, position)
    });
    assert_eq!(
        r#"
# main.py
6 |     x: int = 1
        ^
References:
3 |     x: int = 0
        ^
10 |     return b.x
                  ^
"#
        .trim(),
        report.trim(),
    );
}

// `super().f()` and `Base.f(self)` are bound to `Base.f`, so they cannot reach `Child.f`.
#[test]
fn overridden_method_ignores_statically_bound_calls() {
    let code = r#"
class Base:
    def f(self) -> None: ...

class Child(Base):
    def f(self) -> None:
    #   ^
        super().f()
        Base.f(self)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_global_test_report(state, handle, position)
    });
    assert_eq!(
        r#"
# main.py
6 |     def f(self) -> None:
            ^
References:
3 |     def f(self) -> None: ...
            ^
"#
        .trim(),
        report.trim(),
    );
}

// The same, when the overridden method is defined in another module.
#[test]
fn overridden_method_ignores_statically_bound_calls_across_modules() {
    let base = r#"
class Base:
    def f(self) -> None: ...
"#;
    let main = r#"
from base import Base

class Child(Base):
    def f(self) -> None:
    #   ^
        super().f()
        Base.f(self)
"#;
    let report = get_batched_lsp_operations_report(
        &[("base", base), ("main", main)],
        get_global_test_report,
    );
    assert!(
        report.contains("References:\n")
            && !report.contains("super()")
            && !report.contains("Base.f"),
        "{report}"
    );
}

// A receiver of a sibling class resolves `f` to its own override, so it cannot reach `Child.f`.
// A receiver of the base class can.
#[test]
fn overridden_method_ignores_sibling_override_receivers() {
    let code = r#"
class Base:
    def f(self) -> None: ...

class Child(Base):
    def f(self) -> None: ...
    #   ^

class Other(Base):
    def f(self) -> None: ...

def via_other(x: Other) -> None:
    x.f()

def via_base(x: Base) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_global_test_report(state, handle, position)
    });
    assert_eq!(
        r#"
# main.py
6 |     def f(self) -> None: ...
            ^
References:
3 |     def f(self) -> None: ...
            ^
16 |     x.f()
           ^
"#
        .trim(),
        report.trim(),
    );
}

// A union receiver may hold the base class, so the access counts.
#[test]
fn overridden_method_keeps_union_receivers_with_base() {
    let code = r#"
class Base:
    def f(self) -> None: ...

class Child(Base):
    def f(self) -> None: ...
    #   ^

class Other(Base):
    def f(self) -> None: ...

def via_union(x: Base | Other) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_global_test_report(state, handle, position)
    });
    assert!(report.contains("13 |     x.f()"), "{report}");
}

// Calls in another module than the overridden method go through the index, which must also
// leave out statically bound calls and sibling-override receivers.
#[test]
fn overridden_method_filters_indexed_references() {
    let base = r#"
class Base:
    def f(self) -> None: ...

class Other(Base):
    def f(self) -> None: ...
"#;
    let main = r#"
from base import Base, Other

class Child(Base):
    def f(self) -> None:
    #   ^
        super().f()
        Base.f(self)

def via_other(x: Other) -> None:
    x.f()

def via_base(x: Base) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(
        &[("base", base), ("main", main)],
        get_global_test_report,
    );
    assert_eq!(
        r#"
# base.py

# main.py
5 |     def f(self) -> None:
            ^
References:
3 |     def f(self) -> None: ...
            ^
14 |     x.f()
           ^
"#
        .trim(),
        report.trim(),
    );
}

// A receiver can reach `Child.f` only if its class is an ancestor of `Child`, whether or not that
// class declares `f` itself.
#[test]
fn overridden_method_requires_receiver_to_be_ancestor() {
    let code = r#"
class Base:
    def f(self) -> None: ...

class Mid(Base):
    pass

class Child(Mid):
    def f(self) -> None: ...
    #   ^

class Other(Base):
    pass

def via_mid(x: Mid) -> None:
    x.f()

def via_other(x: Other) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_global_test_report);
    assert_eq!(
        r#"
# main.py
9 |     def f(self) -> None: ...
            ^
References:
3 |     def f(self) -> None: ...
            ^
16 |     x.f()
           ^
"#
        .trim(),
        report.trim(),
    );
}

// The same, when the receiver's access is recorded in the index of another module.
#[test]
fn overridden_method_requires_indexed_receiver_to_be_ancestor() {
    let base = r#"
class Base:
    def f(self) -> None: ...

class Other(Base):
    pass
"#;
    let main = r#"
from base import Base, Other

class Child(Base):
    def f(self) -> None: ...
    #   ^

def via_other(x: Other) -> None:
    x.f()

def via_base(x: Base) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(
        &[("base", base), ("main", main)],
        get_global_test_report,
    );
    assert_eq!(
        r#"
# base.py

# main.py
5 |     def f(self) -> None: ...
            ^
References:
3 |     def f(self) -> None: ...
            ^
12 |     x.f()
           ^
"#
        .trim(),
        report.trim(),
    );
}

// Each constraint of a TypeVar is a separate receiver, so a value of type `T` may be a `Base`.
#[test]
fn overridden_method_keeps_constrained_typevar_receivers() {
    let code = r#"
from typing import TypeVar

class Base:
    def f(self) -> None: ...

class Child(Base):
    def f(self) -> None: ...
    #   ^

class Unrelated:
    def f(self) -> None: ...

T = TypeVar("T", Unrelated, Base)

def g(x: T) -> None:
    x.f()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_global_test_report);
    assert_eq!(
        r#"
# main.py
8 |     def f(self) -> None: ...
            ^
References:
5 |     def f(self) -> None: ...
            ^
17 |     x.f()
           ^
"#
        .trim(),
        report.trim(),
    );
}

// Every class inherits from `object`, so a receiver typed as `object` says no more than `Any`.
#[test]
fn overridden_method_ignores_object_receivers() {
    let code = r#"
class Child:
    def __repr__(self) -> str: ...
    #   ^

def via_object(x: object) -> None:
    x.__repr__()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_global_test_report);
    assert_eq!(
        r#"
# main.py
3 |     def __repr__(self) -> str: ...
            ^
References:
"#
        .trim(),
        report.trim(),
    );
}

// A module attribute is also an export of that module, so it can be imported by name.
#[test]
fn module_attribute_references_include_imports() {
    let foo = r#"
bar = 1
"#;
    let main = r#"
import foo
from foo import bar

foo.bar
#   ^
print(bar)
"#;
    let report =
        get_batched_lsp_operations_report(&[("foo", foo), ("main", main)], get_global_test_report);
    assert_eq!(
        r#"
# foo.py

# main.py
5 | foo.bar
        ^
References:
3 | from foo import bar
                    ^^^
5 | foo.bar
        ^^^
7 | print(bar)
          ^^^
"#
        .trim(),
        report.trim(),
    );
}

// An import is a reference to the definition that it finds, also if another import of the same name
// binds the variable too.
#[test]
fn references_to_a_name_that_two_modules_define() {
    let definition = "def foo(): ...\n#   ^\n";
    let main = "try:\n    from b import foo\nexcept ImportError:\n    from a import foo\nfoo()\n";
    let report = get_batched_lsp_operations_report(
        &[("a", definition), ("b", definition), ("main", main)],
        get_global_test_report,
    );
    assert_eq!(
        r#"
# a.py
1 | def foo(): ...
        ^
References:
4 |     from a import foo
                      ^^^


# b.py
1 | def foo(): ...
        ^
References:
2 |     from b import foo
                      ^^^
5 | foo()
    ^^^


# main.py
"#
        .trim(),
        report.trim(),
    );
}

/// Each `@overload` of a function is a reference to the same symbol as its implementation.
#[test]
fn overloaded_function_references() {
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
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
4 | def g(x: int) -> int: ...
        ^
References:
4 | def g(x: int) -> int: ...
        ^
7 | def g(x: str) -> str: ...
        ^
8 | def g(x):
        ^
11 | g(1)
     ^

8 | def g(x):
        ^
References:
4 | def g(x: int) -> int: ...
        ^
7 | def g(x: str) -> str: ...
        ^
8 | def g(x):
        ^
11 | g(1)
     ^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn references_after_del_of_attribute() {
    let code = r#"
class Foo:
    def bar(self) -> None:
#           ^
        self.a = 1
        del self.a
        self.b = 2
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 |     def bar(self) -> None:
                ^
References:
3 |     def bar(self) -> None:
                ^^^^
5 |         self.a = 1
            ^^^^
6 |         del self.a
                ^^^^
7 |         self.b = 2
            ^^^^
"#
        .trim(),
        report.trim(),
    );
}

/// Every binding of a name in one function scope is the same variable, the parameter included, so
/// the references from any of them are all of them and every read.
#[test]
fn references_of_reassigned_parameter() {
    let code = r#"
def foo(bar, c):
#       ^
    if c:
        bar = 0
#       ^
    return bar
#          ^
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    let references = r#"References:
2 | def foo(bar, c):
            ^^^
5 |         bar = 0
            ^^^
7 |     return bar
               ^^^"#;
    assert_eq!(report.matches(references).count(), 3, "{report}");
}

// Every use of a name after a long chain of writes that starts at a merge is found from the
// definition, and the definition from every use.
#[test]
fn find_refs_after_merge_and_long_chain_of_writes() {
    const N: usize = 197;
    let mut code = String::from(
        "class Foo:\n    a: int | None\n    b: int | None\n    c: int\n\n\
         def f(x: Foo, flag: bool) -> None:\n#     ^\n    if flag:\n        assert x.a is not None\n    \
         else:\n        assert x.b is not None\n",
    );
    for _ in 0..N {
        code.push_str("    x.c = 0\n");
    }
    code.push_str("    x\n#   ^\n");
    let report =
        get_batched_lsp_operations_report(&[("main", &code)], |state, handle, position| {
            let ranges = state.transaction().find_local_references(
                handle,
                position,
                ReferenceOptions::all(true),
            );
            format!("References: {}", ranges.len())
        });
    // The parameter, the two narrows, the writes and the last use, from both cursors.
    assert_eq!(
        report.matches(&format!("References: {}", N + 4)).count(),
        2,
        "got: {report}"
    );
}

// The parameter and every write still refer to the same name across merges and checkpoints.
#[test]
fn find_refs_after_long_chain_of_writes_and_merges() {
    const N: usize = 5200;
    let mut code = String::from(
        "class Foo:\n    a: int | None\n    c: int\n\ndef f(x: Foo, flag: bool) -> None:\n",
    );
    for i in 0..N {
        if i % 50 == 49 {
            code.push_str("    if flag:\n        x.a = 1\n");
        } else {
            code.push_str("    x.c = 0\n");
        }
    }
    code.push_str("    x\n#   ^\n");
    let report =
        get_batched_lsp_operations_report(&[("main", &code)], |state, handle, position| {
            let ranges = state.transaction().find_local_references(
                handle,
                position,
                ReferenceOptions::all(true),
            );
            format!("References: {}", ranges.len())
        });
    // The parameter, the writes and the last use.
    assert!(
        report.contains(&format!("References: {}", N + 2)),
        "got: {report}"
    );
}

// The class body's reads that may fall back to the module's binding are references to the
// class's binding and to the module's.
#[test]
fn class_read_that_may_fall_back_to_module_test() {
    let code = r#"
def c() -> bool: ...
foo = 0
# ^
class Foo:
    if c():
        foo = 1
#       ^
    print(foo)
    print(foo)
print(foo)
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        get_test_report(state, handle, position, true)
    });
    assert_eq!(
        r#"
# main.py
3 | foo = 0
      ^
References:
3 | foo = 0
    ^^^
9 |     print(foo)
              ^^^
10 |     print(foo)
               ^^^
11 | print(foo)
           ^^^

7 |         foo = 1
            ^
References:
7 |         foo = 1
            ^^^
9 |     print(foo)
              ^^^
10 |     print(foo)
               ^^^
"#
        .trim(),
        report.trim(),
    );
}

/// The references of the definition at the cursor in `main`, the first of `files`, in each of the
/// ways the IDE asks for them: with the other assignments of the name, without them, and as
/// highlights.
fn reference_modes(files: &[(&'static str, &str)]) -> String {
    let (handles, state) = mk_multi_file_state(files, Require::Exports, false);
    let handle = handles.get("main").unwrap();
    let [position] = extract_cursors_for_test(files[0].1)[..] else {
        panic!("one cursor");
    };
    let transaction = state.transaction();
    let module = transaction.get_module_info(handle).unwrap();
    let positions = |ranges: Vec<TextRange>| {
        ranges
            .iter()
            .map(|range| module.display_pos(range.start()).to_string())
            .join(", ")
    };
    let without_reassignments = ReferenceOptions {
        include_reassignments: false,
        ..ReferenceOptions::all(true)
    };
    format!(
        "references: {}\nwithout reassignments: {}\nhighlights: {}",
        positions(transaction.find_local_references(handle, position, ReferenceOptions::all(true))),
        positions(transaction.find_local_references(handle, position, without_reassignments)),
        positions(transaction.find_local_occurrences(handle, position)),
    )
}

// A read before the first assignment of a function's local is a reference to the local.
#[test]
fn references_to_a_read_before_the_first_assignment() {
    let report = reference_modes(&[(
        "main",
        "def f():\n    print(x)\n    x = 1\n#   ^\n    print(x)\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 2:11, 3:5, 5:11
without reassignments: 2:11, 3:5, 5:11
highlights: 2:11, 3:5, 5:11
"#
        .trim(),
        "{report}"
    );
}

// A `del` reads the name, and a read after it reaches the `del`, not an assignment.
#[test]
fn references_after_a_deletion() {
    let report = reference_modes(&[(
        "main",
        "abc = 1\n# ^\nprint(abc)\ndel abc\nprint(abc)\nabc = 2\nprint(abc)\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 1:1, 3:7, 4:5, 5:7, 6:1, 7:7
without reassignments: 1:1, 3:7, 4:5, 5:7
highlights: 1:1, 3:7, 4:5, 5:7, 6:1, 7:7
"#
        .trim(),
        "{report}"
    );
}

// Assignments through `global` and `nonlocal` are assignments of the name they declare.
#[test]
fn references_through_global_and_nonlocal() {
    for (code, expected) in [
        (
            "abc = 1\n# ^\ndef f():\n    global abc\n    abc = 2\ndef g():\n    print(abc)\nprint(abc)\n",
            "references: 1:1, 4:12, 5:5, 7:11, 8:7\nwithout reassignments: 1:1, 7:11, 8:7\nhighlights: 1:1, 4:12, 5:5, 7:11, 8:7",
        ),
        (
            "def outer():\n    x = 1\n#   ^\n    def inner():\n        nonlocal x\n        x = 2\n        print(x)\n    print(x)\n",
            "references: 2:5, 5:18, 6:9, 7:15, 8:11\nwithout reassignments: 2:5, 8:11\nhighlights: 2:5, 5:18, 6:9, 7:15, 8:11",
        ),
    ] {
        let report = reference_modes(&[("main", code)]);
        assert_eq!(report.trim(), expected, "{report}");
    }
}

// A name that may be unset where it is read is still read there.
#[test]
fn references_to_a_name_that_may_be_unset() {
    let report = reference_modes(&[(
        "main",
        "def f(c: bool):\n    if c:\n        x = 1\n#       ^\n    print(x)\n    del x\n    print(x)\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 3:9, 5:11, 6:9, 7:11
without reassignments: 3:9, 5:11, 6:9, 7:11
highlights: 3:9, 5:11, 6:9, 7:11
"#
        .trim(),
        "{report}"
    );
}

// A function reads the names of its enclosing scope when it is called, so its read is a reference
// to the assignment before the function, and to none of the `del` after it.
#[test]
fn references_in_a_closure_of_a_deleted_name() {
    let report = reference_modes(&[(
        "main",
        "def f():\n    x = 1\n#   ^\n    def g():\n        print(x)\n    del x\n    g()\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 2:5, 5:15, 6:9
without reassignments: 2:5, 5:15, 6:9
highlights: 2:5, 5:15, 6:9
"#
        .trim(),
        "{report}"
    );
}

// `foo = None` where the import of `foo` fails is one of the definitions that the read after it
// sees, so the read is a reference to it, though go-to-definition goes to the import.
#[test]
fn references_to_an_import_fallback() {
    let report = reference_modes(&[
        (
            "main",
            "try:\n    import foo\nexcept ImportError:\n    foo = None\n#   ^\nprint(foo)\n",
        ),
        ("foo", "x = 1\n"),
    ]);
    assert_eq!(
        report.trim(),
        r#"
references: 4:5, 6:7
without reassignments: 4:5, 6:7
highlights: 4:5, 6:7
"#
        .trim(),
        "{report}"
    );
}

// A read through an import of a name from the module itself is a reference to the definition of
// the name in the module, which the import resolves to.
#[test]
fn references_through_an_import_from_the_module_itself() {
    let report = reference_modes(&[(
        "main",
        "class X: ...\n#     ^\ndef f():\n    from main import X\n    return X\nprint(X)\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 1:7, 5:12, 6:7
without reassignments: 1:7, 5:12, 6:7
highlights: 1:7, 5:12, 6:7
"#
        .trim(),
        "{report}"
    );
}

// An import from another module that re-exports a name of this module, as in an import cycle,
// resolves to the name's definition here, so the reads it reaches are references to it.
#[test]
fn references_through_an_import_from_a_module_that_re_exports_it() {
    let report = reference_modes(&[
        (
            "main",
            "class X: ...\n#     ^\ndef f():\n    from reexport import X\n    return X\nprint(X)\n",
        ),
        ("reexport", "from main import X\n"),
    ]);
    assert_eq!(
        report.trim(),
        r#"
references: 1:7, 5:12, 6:7
without reassignments: 1:7, 5:12, 6:7
highlights: 1:7, 5:12, 6:7
"#
        .trim(),
        "{report}"
    );
}

// A class body reads a name from the module where the class has not set it, so after an `if` that
// sets it in the class on one branch, a read in the class body sees the class's value or the
// module's: the read is a reference to both assignments. A `del` of the name in the class body
// deletes it from the class only, so it is a reference to the class's assignment alone.
#[test]
fn references_to_a_name_that_a_class_body_sets_on_one_branch() {
    for (code, expected) in [
        (
            "abc = 1\n# ^\nclass C:\n    y = abc\n    if c():\n        abc = 2\n    z = abc\nprint(abc)\n",
            "references: 1:1, 4:9, 7:9, 8:7\nwithout reassignments: 1:1, 4:9, 7:9, 8:7\nhighlights: 1:1, 4:9, 7:9, 8:7",
        ),
        (
            "abc = 1\nclass C:\n    y = abc\n    if c():\n        abc = 2\n#       ^\n    z = abc\nprint(abc)\n",
            "references: 5:9, 7:9\nwithout reassignments: 5:9, 7:9\nhighlights: 5:9, 7:9",
        ),
        (
            "abc = 1\n# ^\nclass C:\n    if c():\n        abc = 2\n    del abc\nprint(abc)\n",
            "references: 1:1, 7:7\nwithout reassignments: 1:1, 7:7\nhighlights: 1:1, 7:7",
        ),
        (
            "abc = 1\nclass C:\n    if c():\n        abc = 2\n#       ^\n    del abc\nprint(abc)\n",
            "references: 4:9, 6:9\nwithout reassignments: 4:9, 6:9\nhighlights: 4:9, 6:9",
        ),
    ] {
        let report = reference_modes(&[("main", code)]);
        assert_eq!(report.trim(), expected, "{report}");
    }
}

// Without the other assignments of the name, a definition's references are the reads it reaches,
// also where another definition reaches them too: both functions reach the call after the `if`,
// though go-to-definition goes to the nearer one, and a function's read of a module global
// reaches every assignment of it.
#[test]
fn references_without_reassignments_are_the_reads_a_definition_reaches() {
    let report = reference_modes(&[(
        "main",
        "def foo() -> None: ...\n#    ^\nif bool():\n    def foo() -> None: ...\nfoo()\ndef bar() -> None:\n    foo()\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 1:5, 4:9, 5:1, 7:5
without reassignments: 1:5, 5:1, 7:5
highlights: 1:5, 4:9, 5:1, 7:5
"#
        .trim(),
        "{report}"
    );
}

// After `Foo = decorate(Foo)`, go-to-definition from the reads after the rebinding, and from the
// rebinding itself, goes through the rebinding to the class. So without the other assignments, the
// class's references, which both positions find, include the reads after the rebinding.
#[test]
fn references_to_a_class_rebound_with_itself() {
    for (code, expected) in [
        (
            "def decorate(c): return c\nclass Foo: ...\n#     ^\nFoo = decorate(Foo)\nFoo()\n",
            "references: 2:7, 4:1, 4:16, 5:1\nwithout reassignments: 2:7, 4:16, 5:1\nhighlights: 2:7, 4:1, 4:16, 5:1",
        ),
        (
            "def decorate(c): return c\nclass Foo: ...\nFoo = decorate(Foo)\n# ^\nFoo()\n",
            "references: 2:7, 3:1, 3:16, 5:1\nwithout reassignments: 2:7, 3:16, 5:1\nhighlights: 2:7, 3:1, 3:16, 5:1",
        ),
        // A call can make the class too.
        (
            "from collections import namedtuple\ndef decorate(c): return c\nFoo = namedtuple(\"Foo\", \"x\")\n# ^\nFoo = decorate(Foo)\nFoo(1)\n",
            "references: 3:1, 5:1, 5:16, 6:1\nwithout reassignments: 3:1, 5:16, 6:1\nhighlights: 3:1, 5:1, 5:16, 6:1",
        ),
    ] {
        let report = reference_modes(&[("main", code)]);
        assert_eq!(report.trim(), expected, "{report}");
    }
}

// An import of the name in its own module is another assignment of the name. Without the other
// assignments, the definition that the import resolves to does not get the reads that the import
// shares with a third assignment, which go-to-definition takes to that one.
#[test]
fn references_without_reassignments_to_a_read_that_an_import_from_the_module_itself_shares() {
    let report = reference_modes(&[(
        "main",
        "def foo(): ...\n#   ^\nif bool():\n    foo = 1\nelse:\n    from main import foo\nfoo\n",
    )]);
    assert_eq!(
        report.trim(),
        r#"
references: 1:5, 4:5, 6:22, 7:1
without reassignments: 1:5
highlights: 1:5, 4:5, 6:22, 7:1
"#
        .trim(),
        "{report}"
    );
}

// A shape string with an escape sequence is parsed without the source ranges of its names, so IDE
// features do not take its reads for names in the source.
#[test]
fn test_references_leave_out_shape_string_with_escape() {
    let code = r#"
from typing import Any
from shape_extensions import Shaped, shape_vars

type Alias = Any

@shape_vars("N")
def f(exact: Shaped[int, "Alias"], escaped: Shaped[int, "\x41lias"]) -> None: ...
"#;
    let mut env = shape_extensions_env();
    env.add("main", code);
    let (state, handle) = env.to_state();
    let string_at = |text: &str| {
        TextRange::at(
            TextSize::try_from(code.find(text).unwrap()).unwrap(),
            TextSize::try_from(text.len()).unwrap(),
        )
    };
    let references = state.transaction().find_local_references(
        &handle("main"),
        string_at("Alias =").start(),
        ReferenceOptions::all(false),
    );
    let exact = string_at(r#""Alias""#);
    assert_eq!(
        references,
        [TextRange::new(
            exact.start() + TextSize::from(1),
            exact.end() - TextSize::from(1)
        )]
    );
}

/// The lines with the references that `textDocument/references` finds from each whole-word
/// occurrence of `name` in `files`, with each reference in brackets. Occurrences that find the same
/// references are listed together. The references must not depend on which other files are open.
fn references_from_each_occurrence(files: &[(&'static str, &str)], name: &str) -> String {
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let [indexed, open] = [Require::Indexing, Require::Everything].map(|require| {
        let mut env = TestEnv::new()
            .with_default_require_level(require)
            .with_run_require(require);
        for (file, code) in files {
            env.add(file, code);
        }
        let (state, handle) = env.to_state();
        let mut groups: SmallMap<String, Vec<String>> = SmallMap::new();
        for (file, code) in files {
            let handle = handle(file);
            let mut transaction = state.transaction();
            transaction.run(slice::from_ref(&handle), Require::Everything, None);
            for (position, _) in code.match_indices(name) {
                if is_word(code[..position].chars().next_back())
                    || is_word(code[position + name.len()..].chars().next())
                {
                    continue;
                }
                let position = TextSize::try_from(position).unwrap();
                let definition = transaction
                    .find_definition(
                        &handle,
                        position,
                        FindPreference {
                            import_behavior: ImportBehavior::StopAtRenamedImports,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                    .first()
                    .clone();
                let references = transaction
                    .find_global_references_from_definition(
                        *handle.sys_info(),
                        definition.metadata,
                        TextRangeWithModule::new(definition.module, definition.definition_range),
                        ReferenceOptions::all(true),
                    )
                    .unwrap()
                    .into_iter()
                    .flat_map(|(module, ranges)| {
                        let mut code = module.contents().as_str().to_owned();
                        for range in ranges.into_iter().rev() {
                            code.insert(range.end().to_usize(), ']');
                            code.insert(range.start().to_usize(), '[');
                        }
                        code.lines()
                            .zip(module.contents().lines())
                            .enumerate()
                            .filter(|(_, (marked, original))| marked != original)
                            .map(|(i, (marked, _))| {
                                format!("  {}:{}: {marked}\n", module.name(), i + 1)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                let start = transaction
                    .get_module_info(&handle)
                    .unwrap()
                    .to_lsp_position(position);
                groups.entry(references).or_default().push(format!(
                    "{file}:{}:{}",
                    start.line + 1,
                    start.character + 1
                ));
            }
        }
        groups
            .into_iter()
            .map(|(references, occurrences)| format!("{}\n{references}", occurrences.join(", ")))
            .join("\n")
    });
    assert_eq!(
        indexed, open,
        "the references depend on which files are open"
    );
    indexed
}

// A name is found through every import of it: under another name, spelled with letters that Python
// normalizes, by a star import, as an attribute, and through a module that imports it. A module that
// imports it under another name defines that name, whose references are its own.
#[test]
fn references_through_imports_in_other_modules() {
    let files = [
        ("lib", "def foo(): ...\n"),
        ("direct", "from lib import foo\nfoo()\n"),
        ("renamed", "from lib import foo as f\nf()\n"),
        ("full_width", "from lib import ｆｏｏ as g\ng()\n"),
        ("star", "from lib import *\nfoo()\n"),
        ("attribute", "import lib\nlib.foo()\n"),
        ("through", "from direct import foo\nfoo()\n"),
        ("through_star", "from star import foo\nfoo()\n"),
        ("defines_bar", "from lib import foo as bar\n"),
        ("through_bar", "from defines_bar import bar\nbar()\n"),
    ];
    assert_eq!(
        references_from_each_occurrence(&files, "foo"),
        r#"
lib:1:5, direct:1:17, direct:2:1, renamed:1:17, star:2:1, attribute:2:5, through:1:20, through:2:1, through_star:1:18, through_star:2:1, defines_bar:1:17
  attribute:2: lib.[foo]()
  defines_bar:1: from lib import [foo] as bar
  direct:1: from lib import [foo]
  direct:2: [foo]()
  full_width:1: from lib import [ｆｏｏ] as g
  lib:1: def [foo](): ...
  renamed:1: from lib import [foo] as f
  star:2: [foo]()
  through:1: from direct import [foo]
  through:2: [foo]()
  through_star:1: from star import [foo]
  through_star:2: [foo]()
"#
        .trim_start(),
    );
    assert_eq!(
        references_from_each_occurrence(&files, "bar"),
        r#"
defines_bar:1:24, through_bar:1:25, through_bar:2:1
  defines_bar:1: from lib import foo as [bar]
  through_bar:1: from defines_bar import [bar]
  through_bar:2: [bar]()
"#
        .trim_start(),
    );
}

// Bug: the imports of a definition that is itself spelled with letters that Python normalizes are not
// found, because they have the normalized name.
#[test]
fn references_to_definition_spelled_with_normalized_letters() {
    assert_eq!(
        references_from_each_occurrence(
            &[
                ("lib", "def ｆｏｏ(): ...\nfoo()\n"),
                ("main", "from lib import foo\nfoo()\n"),
            ],
            "foo",
        ),
        r#"
lib:2:1, main:1:17, main:2:1
  lib:1: def [ｆｏｏ](): ...
  lib:2: [foo]()
"#
        .trim_start(),
    );
}

// A module's `__getattr__` defines each name that the module does not, so the imports of such names
// are references to it.
#[test]
fn references_to_module_getattr() {
    assert_eq!(
        references_from_each_occurrence(
            &[
                ("lib", "foo = 1\ndef __getattr__(name: str) -> int: ...\n",),
                ("main", "from lib import foo, bar\nprint(foo, bar)\n"),
            ],
            "__getattr__",
        ),
        r#"
lib:2:5
  lib:2: def [__getattr__](name: str) -> int: ...
  main:1: from lib import foo, [bar]
  main:2: print(foo, [bar])
"#
        .trim_start(),
    );
}

// Every name that refers to a module finds the same references: the module's name in each import, and
// the names that an import binds to it. The definition of the module is the start of its file, which
// is not one of them, because no name is there: line 1 of `foo` is not in the report.
#[test]
fn references_to_module() {
    assert_eq!(
        references_from_each_occurrence(
            &[
                ("foo", "x = 1\nclass C: ...\n"),
                (
                    "main",
                    "import foo\n__all__ = [\"foo\"]\ny: \"foo.C\" = foo.C()\n",
                ),
                (
                    "other",
                    "from foo import x, __file__\nimport foo as f\nprint(f.x, f.__file__)\n",
                ),
                ("through", "from main import foo\nprint(foo.x)\n"),
                (
                    "fallback",
                    "try:\n    import foo\nexcept ImportError:\n    foo = None\nprint(foo)\n",
                ),
            ],
            "foo",
        ),
        r#"
main:1:8, main:2:13, main:3:5, main:3:14, other:1:6, other:2:8, through:1:18, through:2:7, fallback:2:12, fallback:5:7
  fallback:2:     import [foo]
  fallback:5: print([foo])
  main:1: import [foo]
  main:2: __all__ = ["[foo]"]
  main:3: y: "[foo].C" = [foo].C()
  other:1: from [foo] import x, __file__
  other:2: import [foo] as f
  through:1: from main import [foo]
  through:2: print([foo].x)

fallback:4:5
  fallback:4:     [foo] = None
  fallback:5: print([foo])
"#
        .trim_start(),
    );
}

// Bug: only the definition of `__file__`, which every module has, is found, not its references. The
// definition is the start of the module's file, as the module's own is, but the references to the
// module are not references to `__file__`.
#[test]
fn references_to_module_dunder_name() {
    assert_eq!(
        references_from_each_occurrence(
            &[
                ("foo", "x = 1\n"),
                (
                    "main",
                    "import foo\nfrom foo import __file__\nprint(foo.__file__, __file__)\n",
                ),
            ],
            "__file__",
        ),
        r#"
main:2:17, main:3:11, main:3:21
  foo:1: []x = 1
"#
        .trim_start(),
    );
}

// `import foo.bar` names the package `foo` as well as its submodule. `from foo.bar import x` does so
// too, though it does not depend on the contents of `foo`.
#[test]
fn references_to_package_and_submodule() {
    let files = [
        ("foo", ""),
        ("foo.bar", "x = 1\n"),
        (
            "foo.baz",
            "from . import bar\nfrom .bar import x\nprint(bar.x)\n",
        ),
        ("main", "import foo.bar\nprint(foo.bar.x)\n"),
        ("other", "from foo import bar\nprint(bar.x)\n"),
        ("only", "from foo.bar import x\n"),
        (
            "spaced",
            "import foo . bar\nimport foo.\\\n    bar\nprint(foo . bar . x)\n",
        ),
    ];
    assert_eq!(
        references_from_each_occurrence(&files, "foo"),
        r#"
main:1:8, main:2:7, other:1:6, only:1:6, spaced:1:8, spaced:2:8, spaced:4:7
  main:1: import [foo].bar
  main:2: print([foo].bar.x)
  only:1: from [foo].bar import x
  other:1: from [foo] import bar
  spaced:1: import [foo] . bar
  spaced:2: import [foo].\
  spaced:4: print([foo] . bar . x)
"#
        .trim_start(),
    );
    assert_eq!(
        references_from_each_occurrence(&files, "bar"),
        r#"
foo.baz:1:15, foo.baz:2:7, foo.baz:3:7, main:1:12, main:2:11, other:1:17, other:2:7, only:1:10, spaced:1:14, spaced:3:5, spaced:4:13
  foo.baz:1: from . import [bar]
  foo.baz:2: from .[bar] import x
  foo.baz:3: print([bar].x)
  main:1: import foo.[bar]
  main:2: print(foo.[bar].x)
  only:1: from foo.[bar] import x
  other:1: from foo import [bar]
  other:2: print([bar].x)
  spaced:1: import foo . [bar]
  spaced:3:     [bar]
  spaced:4: print(foo . [bar] . x)
"#
        .trim_start(),
    );
}

// Bug: the name in a `global` or `nonlocal` statement is a reference to the module too.
#[test]
fn references_to_module_leave_out_global_statement() {
    assert_eq!(
        references_from_each_occurrence(
            &[
                ("foo", "x = 1\n"),
                (
                    "main",
                    "import foo\ndef f():\n    global foo\n    print(foo.x)\n    foo = None\n",
                ),
            ],
            "foo",
        ),
        r#"
main:1:8, main:3:12, main:4:11
  main:1: import [foo]
  main:4:     print([foo].x)

main:5:5
  main:5:     [foo] = None
"#
        .trim_start(),
    );
}
