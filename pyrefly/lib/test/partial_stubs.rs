/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Tests for shape-stub files marked `# pyrefly: partial`.

use std::path::Path;
use std::path::PathBuf;

use pyrefly_build::handle::Handle;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use tempfile::TempDir;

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
