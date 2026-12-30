/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Tests for shape-stub files marked `# pyrefly: partial`.

use std::path::Path;
use std::path::PathBuf;

use dupe::Dupe;
use pyrefly_build::handle::Handle;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use tempfile::TempDir;

use crate::module::typeshed::typeshed;
use crate::state::require::Require;
use crate::state::state::State;
use crate::state::state::Transaction;
use crate::test::util::TestEnv;

/// A site-package directory holding `files`, given as `(relative path, contents)`.
fn site_packages(files: &[(&str, &str)]) -> TempDir {
    let site = tempfile::tempdir().unwrap();
    for (path, contents) in files {
        let path = site.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    site
}

/// A test environment that checks `main.py` against the site-package directory `site`.
fn env_with_main(site: &Path, main: &str) -> TestEnv {
    let mut env = TestEnv::new().with_site_package_paths(vec![site.to_path_buf()]);
    env.add_with_path("main", "main.py", main);
    env
}

/// Check `main.py` against the site-package directory `site`, as its `# E:` comments expect.
fn check_main(site: &Path, main: &str) {
    check_main_in(env_with_main(site, main));
}

/// Check `main.py` in `env`, as its `# E:` comments expect.
fn check_main_in(env: TestEnv) {
    let (state, handle) = env.to_state();
    state
        .transaction()
        .get_errors([&handle("main")])
        .check_against_expectations()
        .unwrap();
}

/// Check the file at `path` in the site-package directory `site`, which provides `module`, as its
/// `# E:` comments expect.
fn check_site_file(site: &Path, module: &str, path: &str) {
    let env = env_with_main(site, "");
    let handle = Handle::new(
        ModuleName::from_str(module),
        ModulePath::filesystem(site.join(path)),
        env.sys_info(),
    );
    check_file(env, handle);
}

/// Check the module of `handle` in `env`, as its `# E:` comments expect.
fn check_file(env: TestEnv, handle: Handle) {
    let (state, _) = env.to_state();
    let mut transaction = state.new_committable_transaction(Require::Errors, None);
    transaction
        .as_mut()
        .run(&[handle.dupe()], Require::Errors, None);
    transaction
        .as_ref()
        .get_errors([&handle])
        .check_against_expectations()
        .unwrap();
}

/// The errors in the in-memory module `module` at `path`, as `line: message`.
fn errors_in(env: &TestEnv, module: &str, path: &str) -> Vec<String> {
    let handle = Handle::new(
        ModuleName::from_str(module),
        ModulePath::memory(PathBuf::from(path)),
        env.sys_info(),
    );
    let (state, _) = env.clone().to_state();
    state
        .transaction()
        .get_errors([&handle])
        .collect_errors()
        .ordinary
        .iter()
        .map(|error| {
            format!(
                "{}: {}",
                error.display_range().start.line_within_file(),
                error.msg()
            )
        })
        .collect()
}

#[test]
fn test_partial_directive_after_docstring() {
    let mut env = TestEnv::new();
    let path = "foo-shape-stubs/__init__.pyi";
    env.add_with_path(
        "foo",
        path,
        r#""""Shape-aware stubs for `foo`."""

# pyrefly: partial

x: int
"#,
    );
    assert_eq!(errors_in(&env, "foo", path), Vec::<String>::new());
}

#[test]
fn test_partial_directive_after_statement() {
    let mut env = TestEnv::new();
    let path = "foo-shape-stubs/__init__.pyi";
    env.add_with_path("foo", path, "x: int\n# pyrefly: partial\n");
    assert_eq!(
        errors_in(&env, "foo", path),
        ["2: `# pyrefly: partial` must come before the first statement"]
    );
}

#[test]
fn test_misplaced_partial_directive_is_not_suppressed() {
    let mut env = TestEnv::new();
    let path = "foo-shape-stubs/__init__.pyi";
    env.add_with_path(
        "foo",
        path,
        "# pyrefly: ignore-errors\nx: int\n# pyrefly: ignore\n# pyrefly: partial\n",
    );
    assert_eq!(
        errors_in(&env, "foo", path),
        ["4: `# pyrefly: partial` must come before the first statement"]
    );
}

#[test]
fn test_partial_directive_outside_shape_stubs() {
    let mut env = TestEnv::new();
    let path = "foo-stubs/__init__.pyi";
    env.add_with_path("foo", path, "# pyrefly: partial\nx: int\n");
    assert_eq!(
        errors_in(&env, "foo", path),
        ["1: `# pyrefly: partial` is only supported in shape-stub packages"]
    );
}

/// The messages of the errors in the module of `handle`.
fn error_messages(transaction: &Transaction, handle: &Handle) -> Vec<String> {
    transaction
        .get_errors([handle])
        .collect_errors()
        .ordinary
        .iter()
        .map(|error| error.msg())
        .collect()
}

/// Write `contents` to the file at `path`, and recheck `main` with the change.
fn edit_and_recheck(state: &State, path: PathBuf, contents: &str, main: &Handle) {
    std::fs::write(&path, contents).unwrap();
    let mut transaction = state.new_committable_transaction(Require::Exports, None);
    transaction.as_mut().invalidate_disk(&[path]);
    transaction
        .as_mut()
        .run(&[main.dupe()], Require::Everything, None);
    state.commit_transaction(transaction, None);
}

/// The handles of module `foo`, as `main` imports it, and of the module beneath it, which is
/// imported by its reserved name.
fn foo_and_module_beneath(transaction: &Transaction, main: &Handle) -> (Handle, Handle) {
    let foo = ModuleName::from_str("foo");
    let overlay = transaction
        .import_handle(main, foo, None)
        .finding()
        .unwrap();
    let upstream = transaction
        .import_handle(&overlay, ModuleName::upstream(foo), None)
        .finding()
        .unwrap();
    (overlay, upstream)
}

#[test]
fn test_upstream_module_is_separate_from_normal_load() {
    let site = site_packages(&[
        ("foo/__init__.py", "class C: ...\n"),
        (
            "foo-shape-stubs/__init__.pyi",
            "# pyrefly: partial\nclass C: ...\n",
        ),
    ]);
    let (state, handle) = env_with_main(site.path(), "import foo\n").to_state();
    let transaction = state.transaction();
    let foo = ModuleName::from_str("foo");
    let (overlay, upstream) = foo_and_module_beneath(&transaction, &handle("main"));
    let overlay_path = ModulePath::filesystem(site.path().join("foo-shape-stubs/__init__.pyi"));
    let upstream_path = ModulePath::filesystem(site.path().join("foo/__init__.py"));
    assert_eq!(overlay.path(), &overlay_path);
    // The module beneath keeps the name of the module it is beneath, and records the partial file.
    assert_eq!(upstream.module(), foo);
    assert_eq!(upstream.path(), &upstream_path);
    assert_eq!(upstream.key().overlay(), Some(&overlay_path));
    assert_ne!(
        upstream,
        Handle::new(foo, upstream_path, *overlay.sys_info()),
        "the module beneath is a different module from the same file loaded normally"
    );
    // Classes take their identity from the loaded module's key.
    assert_eq!(
        transaction.get_or_load(&upstream).module_info.key(),
        upstream.key()
    );
}

#[test]
fn test_overlay_class_extends_upstream_original() {
    let site = site_packages(&[
        (
            "foo/__init__.py",
            r#"
class C:
    def upstream_method(self) -> int:
        return 0
    def shaped(self) -> object:
        return 0
"#,
        ),
        (
            "foo-shape-stubs/__init__.pyi",
            r#"# pyrefly: partial
from __upstream__ import C as _UpstreamC

class C(_UpstreamC):
    def shaped(self) -> str: ...
"#,
        ),
    ]);
    check_main(
        site.path(),
        r#"
from typing import assert_type
import foo
assert_type(foo.C().upstream_method(), int)
assert_type(foo.C().shaped(), str)
"#,
    );
}

#[test]
fn test_plain_upstream_imports() {
    let site = site_packages(&[
        (
            "foo/__init__.py",
            r#"
class C:
    def upstream_method(self) -> int:
        return 0
"#,
        ),
        ("foo/sub.py", "Y: int = 0\n"),
        (
            "foo-shape-stubs/__init__.pyi",
            r#"# pyrefly: partial
import __upstream__
import __upstream__ as up
import __upstream__.sub as sub
import __upstream__.sub  # E: `import __upstream__.sub` needs an alias

class C(__upstream__.C): ...
class D(up.C): ...
Y = sub.Y
"#,
        ),
    ]);
    check_site_file(site.path(), "foo", "foo-shape-stubs/__init__.pyi");
    check_main(
        site.path(),
        r#"
from typing import assert_type
import foo
assert_type(foo.C().upstream_method(), int)
assert_type(foo.D().upstream_method(), int)
assert_type(foo.Y, int)
"#,
    );
}

#[test]
fn test_partial_initializer_imports_overlay_submodule() {
    // `from . import sub` imports from the file's own package, which is the overlay, not upstream.
    let site = site_packages(&[
        ("foo/__init__.py", ""),
        ("foo/sub.py", "X: int = 0\n"),
        (
            "foo-shape-stubs/__init__.pyi",
            "# pyrefly: partial\nfrom . import sub as sub\n",
        ),
        ("foo-shape-stubs/sub.pyi", "X: str\n"),
    ]);
    check_main(
        site.path(),
        r#"
from typing import assert_type
import foo
assert_type(foo.sub.X, str)
"#,
    );
}

#[test]
fn test_upstream_import_outside_partial_file() {
    let site = site_packages(&[]);
    check_main(
        site.path(),
        "from __upstream__ import x  # E: Cannot find module `__upstream__`\n",
    );
}

#[test]
fn test_module_beneath_from_source_db() {
    // `TestEnv` resolves its in-memory modules through a source database.
    let mut env = TestEnv::new();
    env.add_with_path("foo", "foo/__init__.py", "def g() -> int: ...\n");
    env.add_with_path(
        "foo",
        "foo-shape-stubs/__init__.pyi",
        "# pyrefly: partial\nfrom __upstream__ import g as g\n",
    );
    env.add_with_path(
        "main",
        "main.py",
        "from typing import assert_type\nfrom foo import g\nassert_type(g(), int)\n",
    );
    check_main_in(env);
}

#[test]
fn test_module_beneath_refers_to_overlay_by_shared_name() {
    // Two shape-stub packages for `foo`, of which the finder picks the first. A module beneath the
    // second still refers to the second by the name they share.
    let first = site_packages(&[("foo-shape-stubs/__init__.pyi", "# pyrefly: partial\n")]);
    let second = site_packages(&[
        ("foo/__init__.py", ""),
        ("foo-shape-stubs/__init__.pyi", "# pyrefly: partial\n"),
    ]);
    let env = TestEnv::new().with_site_package_paths(vec![
        first.path().to_path_buf(),
        second.path().to_path_buf(),
    ]);
    let (state, _) = env.to_state();
    let foo = ModuleName::from_str("foo");
    let overlay = ModulePath::filesystem(second.path().join("foo-shape-stubs/__init__.pyi"));
    let upstream = Handle::from_key(
        ModuleKey::upstream(
            foo,
            &ModulePath::filesystem(second.path().join("foo/__init__.py")),
            &overlay,
        ),
        TestEnv::new().sys_info(),
    );
    let transaction = state.transaction();
    assert_eq!(
        transaction
            .import_handle(&upstream, foo, None)
            .finding()
            .map(|handle| handle.path().dupe()),
        Some(overlay)
    );
}

#[test]
fn test_alias_from_module_beneath_does_not_load_it_again() {
    let site = site_packages(&[
        ("foo/__init__.py", "type X = int | list[X]\n"),
        ("foo-shape-stubs/__init__.pyi", "# pyrefly: partial\n"),
    ]);
    let env = env_with_main(site.path(), "from foo import X\nx: X = [1, [2]]\n");
    let plain = Handle::new(
        ModuleName::from_str("foo"),
        ModulePath::filesystem(site.path().join("foo/__init__.py")),
        env.sys_info(),
    );
    let (state, handle) = env.to_state();
    let transaction = state.transaction();
    transaction
        .get_errors([&handle("main")])
        .check_against_expectations()
        .unwrap();
    // Resolving the alias reuses the module beneath rather than loading its file again.
    assert!(!transaction.handles().contains(&plain));
}

/// An upstream module whose own code refers to `C`, and a partial file that replaces `C`.
fn rewiring_site() -> TempDir {
    site_packages(&[
        (
            "foo/__init__.py",
            r#"
class C:
    def upstream_method(self) -> int:
        return 0
def make() -> C:
    return C()
x = make().shaped()
"#,
        ),
        (
            "foo-shape-stubs/__init__.pyi",
            r#"# pyrefly: partial
from __upstream__ import C as _UpstreamC, make as make

class C(_UpstreamC):
    def shaped(self) -> str: ...
"#,
        ),
    ])
}

#[test]
fn test_upstream_code_sees_overlay_class() {
    let site = rewiring_site();
    check_main(
        site.path(),
        r#"
from typing import assert_type
import foo
assert_type(foo.make(), foo.C)
assert_type(foo.make().shaped(), str)
assert_type(foo.make().upstream_method(), int)
"#,
    );
}

#[test]
fn test_rewiring_applies_only_to_module_beneath() {
    let site = rewiring_site();
    let (state, handle) = env_with_main(site.path(), "import foo\n").to_state();
    let (overlay, upstream) = foo_and_module_beneath(&state.transaction(), &handle("main"));
    let normal = Handle::new(
        ModuleName::from_str("foo"),
        ModulePath::filesystem(site.path().join("foo/__init__.py")),
        *overlay.sys_info(),
    );
    let mut transaction = state.new_committable_transaction(Require::Errors, None);
    transaction
        .as_mut()
        .run(&[upstream.dupe(), normal.dupe()], Require::Errors, None);
    // Beneath the partial file, `make` returns the overlay's `C`, which has `shaped`.
    assert_eq!(
        error_messages(transaction.as_ref(), &upstream),
        Vec::<String>::new()
    );
    // The same file loaded normally still sees its own `C`.
    assert_eq!(
        error_messages(transaction.as_ref(), &normal),
        ["Object of class `C` has no attribute `shaped`"]
    );
}

#[test]
fn test_rewiring_follows_edits_to_partial_file() {
    let overlay =
        |extra: &str| format!("# pyrefly: partial\nfrom __upstream__ import make as make\n{extra}");
    let site = site_packages(&[
        (
            "foo/__init__.py",
            "class C: ...\ndef make() -> C:\n    return C()\n",
        ),
        ("foo-shape-stubs/__init__.pyi", &overlay("")),
    ]);
    let (state, handle) =
        env_with_main(site.path(), "import foo\nfoo.make().shaped()\n").to_state();
    let main = handle("main");
    assert_eq!(
        error_messages(&state.transaction(), &main),
        ["Object of class `C` has no attribute `shaped`"]
    );

    // Once the partial file defines `C`, `make` in the module beneath returns the file's `C`.
    edit_and_recheck(
        &state,
        site.path().join("foo-shape-stubs/__init__.pyi"),
        &overlay(
            "from __upstream__ import C as _UpstreamC\nclass C(_UpstreamC):\n    def shaped(self) -> str: ...\n",
        ),
        &main,
    );
    assert_eq!(
        error_messages(&state.transaction(), &main),
        Vec::<String>::new()
    );
}

/// An upstream module with names that a partial file doesn't define, one of which the partial file
/// imports for its own code.
fn fallback_site() -> TempDir {
    site_packages(&[
        (
            "foo/__init__.py",
            r#"
import os
__all__ = ["helper", "C", "Size"]
class Size: ...
class C:
    def upstream_method(self) -> int:
        return 0
def helper() -> Size:
    return Size()
CONST: int = 1
_private: int = 0
"#,
        ),
        (
            "foo-shape-stubs/__init__.pyi",
            r#"# pyrefly: partial
from __upstream__ import C as _UpstreamC, Size

class C(_UpstreamC):
    def size(self) -> Size: ...
"#,
        ),
    ])
}

#[test]
fn test_partial_file_falls_back_to_upstream_names() {
    let site = fallback_site();
    check_main(
        site.path(),
        r#"
from typing import assert_type
import foo
from foo import CONST, Size, helper
assert_type(helper(), Size)
assert_type(CONST, int)
assert_type(foo._private, int)
assert_type(foo.__all__, list[str])
assert_type(foo.C().size(), Size)
assert_type(foo.C().upstream_method(), int)
"#,
    );
}

#[test]
fn test_partial_file_code_does_not_see_unimported_upstream_names() {
    // Upstream's `abs` doesn't shadow the builtin in the partial file, though importers of `foo` get
    // upstream's.
    let site = site_packages(&[
        (
            "foo/__init__.py",
            r#"
class Size: ...
def abs(x: int) -> str:
    return ""
"#,
        ),
        (
            "foo-shape-stubs/__init__.pyi",
            r#"# pyrefly: partial
absolute = abs(1)
def size() -> Size: ...  # E: Could not find name `Size`
"#,
        ),
    ]);
    check_site_file(site.path(), "foo", "foo-shape-stubs/__init__.pyi");
    check_main(
        site.path(),
        r#"
from typing import assert_type
import foo
assert_type(foo.absolute, int)
assert_type(foo.abs(1), str)
"#,
    );
}

#[test]
fn test_fallback_follows_edits_to_upstream() {
    let upstream = |extra: &str| format!("class C: ...\n{extra}");
    let site = site_packages(&[
        ("foo/__init__.py", &upstream("")),
        (
            "foo-shape-stubs/__init__.pyi",
            "# pyrefly: partial\nclass C: ...\n",
        ),
    ]);
    let (state, handle) = env_with_main(site.path(), "from foo import added\n").to_state();
    let main = handle("main");
    assert_eq!(
        error_messages(&state.transaction(), &main),
        ["Could not import `added` from `foo`"]
    );

    edit_and_recheck(
        &state,
        site.path().join("foo/__init__.py"),
        &upstream("added: int = 0\n"),
        &main,
    );
    assert_eq!(
        error_messages(&state.transaction(), &main),
        Vec::<String>::new()
    );
}

#[test]
fn test_adding_partial_directive_updates_importers() {
    let site = site_packages(&[
        ("foo/__init__.py", "class C: ...\nadded: int = 0\n"),
        ("foo-shape-stubs/__init__.pyi", "class C: ...\n"),
    ]);
    let (state, handle) = env_with_main(site.path(), "from foo import added\n").to_state();
    let main = handle("main");
    assert_eq!(
        error_messages(&state.transaction(), &main),
        ["Could not import `added` from `foo`"]
    );

    edit_and_recheck(
        &state,
        site.path().join("foo-shape-stubs/__init__.pyi"),
        "# pyrefly: partial\nclass C: ...\n",
        &main,
    );
    assert_eq!(
        error_messages(&state.transaction(), &main),
        Vec::<String>::new()
    );
}

#[test]
fn test_partial_file_keeps_upstream_names_left_out_of_all() {
    // Upstream's `__all__` leaves out `hidden`, which only its star import binds, but importers can
    // still import `hidden` from it by name.
    let site = site_packages(&[
        (
            "foo/__init__.py",
            "from bar import *\n__all__ = [\"public\"]\npublic: int = 0\n",
        ),
        ("bar.py", "hidden: str = \"\"\n"),
        ("foo-shape-stubs/__init__.pyi", "# pyrefly: partial\n"),
    ]);
    check_main(
        site.path(),
        r#"
from typing import assert_type
from foo import hidden
assert_type(hidden, str)
"#,
    );
}

#[test]
fn test_partial_file_star_import_uses_upstream_all() {
    let site = fallback_site();
    check_main(
        site.path(),
        r#"
from foo import *
helper()
C().size()
CONST  # E: Could not find name `CONST`
"#,
    );
}

#[test]
fn test_partial_file_keeps_upstream_implicit_reexports() {
    let site = fallback_site();
    check_main_in(
        env_with_main(
            site.path(),
            "from foo import os  # E: `os` is not exported from module `foo`\n",
        )
        .enable_implicit_reexport_error(),
    );
}

#[test]
fn test_upstream_class_that_partial_file_does_not_replace_stays_known() {
    // `cached_property.cached_property` is a known class, which Pyrefly treats as a property
    // decorator whatever its definition says.
    let site = site_packages(&[
        (
            "cached_property/__init__.py",
            "class cached_property:\n    def __init__(self, func: object) -> None: ...\n",
        ),
        (
            "cached_property-shape-stubs/__init__.pyi",
            "# pyrefly: partial\ndef helper() -> int: ...\n",
        ),
    ]);
    check_main(
        site.path(),
        r#"
from typing import assert_type
from cached_property import cached_property
class A:
    @cached_property
    def x(self) -> int:
        return 0
assert_type(A().x, int)
"#,
    );
}

#[test]
fn test_typeshed_overlay_has_no_errors() {
    let env = TestEnv::new();
    let builtins = ModuleName::builtins();
    let overlay = typeshed().unwrap().find_overlay(builtins).unwrap();
    let handle = Handle::new(builtins, overlay, env.sys_info());
    check_file(env, handle);
}
