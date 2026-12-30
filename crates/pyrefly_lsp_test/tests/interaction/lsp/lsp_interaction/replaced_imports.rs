/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! IDE features on code that uses modules that `replace-imports-with-any` replaces.

use std::fs;

use lsp_types::SymbolKind;
use lsp_types::TypeHierarchySupertypesRequest;
use lsp_types::Uri;
use pyrefly_lsp_test::object_model::InitializeSettings;
use pyrefly_lsp_test::object_model::LspInteraction;
use serde_json::json;
use tempfile::TempDir;

const REPLACE_LIB: &str = "replace-imports-with-any = [\"lib.*\"]\n";

/// Defines a class through a base class in another module, and values whose types depend on more
/// than the class that is called.
const LIBRARY: &str = r#"
from typing import NoReturn, TypeIs
from lib.core import Base

class Foo(Base):
    def __init__(self, size: int) -> None: ...
    def run(self) -> int: ...

class Conn:
    def query(self) -> int: ...

class Connect:
    def __new__(cls, name: str) -> Conn: ...

class Field:
    def __get__(self, instance: object, owner: object = None) -> str: ...

def find() -> Foo | None: ...
def is_str(x: object) -> TypeIs[str]: ...
def fail() -> NoReturn: ...
"#;

const LIBRARY_CORE: &str = "class Base:\n    def inherited(self) -> str: ...\n";

struct Project {
    root: TempDir,
    interaction: LspInteraction,
}

/// Starts a server on a project with the library `lib`, the given files and `config`, and opens
/// `main.py`.
fn open_project(config: &str, files: &[(&str, &str)]) -> Project {
    let root = TempDir::new().unwrap();
    let config = format!(
        "python-version = \"3.13\"\nsearch-path = [\".\"]\nsite-package-path = [\"packages\"]\n{config}"
    );
    for (path, contents) in [
        ("pyrefly.toml", config.as_str()),
        ("packages/lib/__init__.py", LIBRARY),
        ("packages/lib/core.py", LIBRARY_CORE),
    ]
    .iter()
    .chain(files)
    {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    let mut interaction = LspInteraction::new();
    interaction.set_root(root.path().to_path_buf());
    interaction
        .initialize(InitializeSettings::default())
        .unwrap();
    interaction.client.did_open("main.py");
    Project { root, interaction }
}

impl Project {
    fn expect_hover(&self, line: u32, column: u32, check: impl Fn(&str) -> bool) {
        self.interaction
            .client
            .hover("main.py", line, column)
            .expect_hover_response_with_markup(|text| text.is_some_and(&check))
            .unwrap();
    }

    fn expect_labels(&self, line: u32, column: u32, check: impl Fn(&[&str]) -> bool) {
        self.interaction
            .client
            .completion("main.py", line, column)
            .expect_completion_response_with(|list| {
                check(
                    &list
                        .items
                        .iter()
                        .map(|item| item.label.as_str())
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap();
    }

    fn expect_signature(&self, line: u32, column: u32, label: &str) {
        self.interaction
            .client
            .signature_help("main.py", line, column)
            .expect_response_with(|help| {
                help.is_some_and(|help| {
                    help.signatures.iter().map(|x| x.label.as_str()).eq([label])
                })
            })
            .unwrap();
    }
}

// bug = "Hover shows `Unknown` for values from a replaced import."
#[test]
fn hover_shows_types_of_values_from_replaced_imports() {
    let values = [
        ("lib.Foo(1)", "lib.Foo"),
        ("lib.Foo(1).inherited()", "str"),
        ("lib.Connect(\"a\")", "lib.Conn"),
        ("Mine().field", "str"),
        ("Mine().find().run()", "int"),
        ("[lib.Foo(1)] if cond else [1]", "list[lib.Foo] | list[int]"),
        ("found if found is not None else 1", "lib.Foo | int"),
    ];
    let mut main = "import lib\ncond = bool()\nfound = lib.find()\nclass Mine:\n    field = lib.Field()\n    def find(self) -> lib.Foo: ...\n".to_owned();
    let first_line = main.lines().count() as u32;
    for (expression, _) in values {
        main.push_str(&format!("value = {expression}\n"));
    }
    let project = open_project(REPLACE_LIB, &[("main.py", &main)]);
    for (line, _) in (first_line..).zip(values) {
        project.expect_hover(line, 0, |text| text.contains("Unknown"));
    }
    project.interaction.shutdown().unwrap();
}

// bug = "Hover shows the types that type checking sees, or `Unknown`."
/// In these statements, type checking sees no `Any`, or sees it only in the definition that the
/// statement refers to.
#[test]
fn hover_on_code_that_depends_on_replaced_imports() {
    let main = r#"
import lib

def narrow(x: int | str, y: int | None) -> None:
    if lib.is_str(x):
        x
    if y is None:
        lib.fail()
    y

def take(foo: lib.Foo) -> None: ...
take(foo=lib.Foo(1))
"#;
    let project = open_project(REPLACE_LIB, &[("main.py", main)]);
    project.expect_hover(5, 8, |text| text.contains("x: int | str\n"));
    project.expect_hover(8, 4, |text| text.contains("y: int | None\n"));
    project.expect_hover(11, 5, |text| text.contains("foo: Unknown\n"));
    project.interaction.shutdown().unwrap();
}

// bug = "Hover shows `Unknown` for a value from a file whose own config replaces the import."
#[test]
fn hover_on_value_from_file_whose_config_replaces_imports() {
    let project = open_project(
        "",
        &[
            (
                "facade/pyrefly.toml",
                &format!("site-package-path = [\"../packages\"]\n{REPLACE_LIB}"),
            ),
            ("facade/__init__.py", "import lib\nmade = lib.Foo(1)\n"),
            ("main.py", "from facade import made\nmade\n"),
        ],
    );
    project.expect_hover(1, 0, |text| text.contains("made: Unknown\n"));
    project.interaction.shutdown().unwrap();
}

/// `Mine` gets `inherited` and its constructor from a replaced class.
const MINE: &str = r#"
from lib import Foo

class Mine(Foo):
    def own(self) -> int: ...

mine = Mine(1)
mine.inherited()
mine.
"#;

// bug = "IDE features do not see the members that a class inherits from a replaced class."
#[test]
fn members_inherited_from_replaced_class() {
    let project = open_project(REPLACE_LIB, &[("main.py", MINE)]);
    project.expect_hover(7, 6, |text| text.contains("Unknown"));
    project.expect_signature(6, 12, "type[Mine]");
    project
        .interaction
        .client
        .definition("main.py", 7, 6)
        .expect_response_with(|response| response.is_none())
        .unwrap();
    project.expect_labels(8, 5, |labels| {
        labels.contains(&"own") && !labels.contains(&"inherited")
    });
    project.interaction.shutdown().unwrap();
}

// bug = "IDE features do not see the members if only another file has the replacement."
#[test]
fn members_inherited_through_file_with_other_config() {
    let project = open_project(
        "replace-imports-with-any = []\n[[sub-config]]\nmatches = \"mine.py\"\nreplace-imports-with-any = [\"lib.*\"]\n",
        &[
            (
                "mine.py",
                "from lib import Foo\nclass Mine(Foo):\n    def own(self) -> int: ...\n",
            ),
            (
                "main.py",
                "from mine import Mine\nmine = Mine(1)\nmine.inherited()\nmine.\n",
            ),
        ],
    );
    project.expect_hover(2, 6, |text| text.contains("Unknown"));
    project.expect_labels(3, 5, |labels| {
        labels.contains(&"own") && !labels.contains(&"inherited")
    });
    project.interaction.shutdown().unwrap();
}

// bug = "The supertypes leave out the replaced base classes."
#[test]
fn supertypes_of_class_with_replaced_base() {
    let project = open_project(REPLACE_LIB, &[("main.py", MINE)]);
    let range = json!({"start": {"line": 3, "character": 6}, "end": {"line": 3, "character": 10}});
    project
        .interaction
        .client
        .send_request::<TypeHierarchySupertypesRequest>(json!({
            "item": {
                "name": "Mine",
                "kind": SymbolKind::Class,
                "uri": Uri::from_file_path(project.root.path().join("main.py")).unwrap(),
                "range": range,
                "selectionRange": range,
            }
        }))
        .expect_response_with(|items| {
            items.is_some_and(|items| items.iter().map(|item| item.name.as_str()).eq(["object"]))
        })
        .unwrap();
    project.interaction.shutdown().unwrap();
}
