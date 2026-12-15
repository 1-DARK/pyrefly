/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Tests for shape-stub files marked `# pyrefly: partial`.

use std::path::PathBuf;

use pyrefly_build::handle::Handle;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;

use crate::test::util::TestEnv;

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
