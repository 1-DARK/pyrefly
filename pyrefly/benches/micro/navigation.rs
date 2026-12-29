/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Microbenchmarks of the requests that an editor sends about the name at its cursor:
//! `prepareRename`, rename, find-references and highlights. The file is open and checked before the
//! measurement.

use std::cell::LazyCell;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use criterion::Criterion;
use criterion::criterion_group;
use dupe::Dupe;
use pyrefly::library::library::library::library::FileContents;
use pyrefly::library::library::library::library::NavigationBench;
use pyrefly::library::library::library::library::Require;
use pyrefly_build::handle::Handle;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::sys_info::PythonPlatform;
use pyrefly_python::sys_info::PythonVersion;
use pyrefly_python::sys_info::SysInfo;

use crate::BENCH_FILE;
use crate::SHARED_STATE;
use crate::checked;
use crate::joined;

/// The name of a request, and a function that sends it and returns the number of results.
type Request = (&'static str, fn(&mut NavigationBench) -> usize);

const PREPARE_RENAME: Request = ("prepare_rename", |editor| editor.prepare_rename().into());
const RENAME: Request = ("rename", |editor| editor.rename());
const REFERENCES: Request = ("references", |editor| editor.references());
const HIGHLIGHTS: Request = ("highlights", |editor| editor.highlights());

/// Checks `source` as an open file, with the cursor at the last `name` in it.
fn open(source: String, name: &str) -> NavigationBench<'static> {
    let handle = Handle::new(
        ModuleName::from_str("bench"),
        ModulePath::memory(PathBuf::from(BENCH_FILE)),
        SysInfo::new(PythonVersion::default(), PythonPlatform::default()),
    );
    let mut transaction = SHARED_STATE.transaction();
    transaction.set_memory(vec![(
        PathBuf::from(BENCH_FILE),
        Some(Arc::new(FileContents::from_source(source))),
    )]);
    transaction.run(&[handle.dupe()], Require::Everything, None);
    NavigationBench::new(transaction, handle, name)
}

/// Measures each request at the last `name` in `source`, after asserting its number of results.
/// The requests share the open file, which only a benchmark that runs opens.
fn measure_requests(
    c: &mut Criterion,
    case: &str,
    name: &str,
    source: fn() -> String,
    requests: &[(Request, usize)],
) {
    let editor = LazyCell::new(|| RefCell::new(open(source(), name)));
    for ((request, send), results) in requests {
        let id = format!("navigation/{case}_{request}");
        c.bench_function(
            &id,
            checked(
                || assert_eq!(send(&mut editor.borrow_mut()), *results, "{id}"),
                || send(&mut editor.borrow_mut()),
            ),
        );
    }
}

/// A name that an import binds and 1,000 assignments bind again. Each request has to find all of
/// the assignments, and only rename changes the import too.
fn reassigned_import(c: &mut Criterion) {
    measure_requests(
        c,
        "reassigned_import_1000",
        "loads",
        || {
            format!(
                "from json import loads\n{}loads\n",
                "loads = 0\n".repeat(1000)
            )
        },
        &[
            (PREPARE_RENAME, 1),
            (RENAME, 1002),
            (REFERENCES, 1001),
            (HIGHLIGHTS, 1001),
        ],
    );
}

/// A function with 400 `@overload` signatures, which are all definitions of its name.
fn overload_chain(c: &mut Criterion) {
    measure_requests(
        c,
        "overload_chain_400",
        "foo",
        || {
            let signatures = joined(400, "", |i| {
                format!("@overload\ndef foo(x: Literal[{i}]) -> int: ...\n")
            });
            format!(
                "from typing import Literal, overload\n{signatures}def foo(x: int) -> int: ...\nfoo(0)\n"
            )
        },
        &[(REFERENCES, 402)],
    );
}

/// The parameter of a function with 400 `@overload` signatures, which are all definitions of it.
fn overload_parameter(c: &mut Criterion) {
    measure_requests(
        c,
        "overload_parameter_400",
        "x",
        || {
            let signatures = joined(400, "", |i| {
                format!("@overload\ndef foo(x: Literal[{i}]) -> int: ...\n")
            });
            format!(
                "from typing import Literal, overload\n{signatures}def foo(x: int) -> int:\n    return x\n"
            )
        },
        &[(HIGHLIGHTS, 402)],
    );
}

/// A pytest fixture that 1,000 tests request. Its references include those of the parameter of each
/// test.
fn pytest_fixture(c: &mut Criterion) {
    measure_requests(
        c,
        "pytest_fixture_1000",
        "foo",
        || {
            let tests = joined(1000, "", |i| {
                format!("def test_{i}(foo: int) -> None:\n    assert foo == {i}\n")
            });
            format!("import pytest\n@pytest.fixture\ndef foo() -> int: ...\n{tests}")
        },
        &[(HIGHLIGHTS, 2001)],
    );
}

/// A name that 300 functions assign through `global`.
fn global_statements(c: &mut Criterion) {
    measure_requests(
        c,
        "global_statements_300",
        "foo",
        || {
            let functions = joined(300, "", |i| {
                format!("def f{i}() -> None:\n    global foo\n    foo = {i}\n")
            });
            format!("foo = 0\n{functions}foo\n")
        },
        &[(REFERENCES, 602)],
    );
}

/// A function with 5 calls, in a file with 40 classes.
fn ordinary_file(c: &mut Criterion) {
    measure_requests(
        c,
        "ordinary_file",
        "foo",
        || {
            let classes = joined(40, "", |i| {
                let name = if i % 8 == 0 {
                    "foo(self.name)"
                } else {
                    "self.name"
                };
                format!(
                    r#"

@dataclass
class C{i}:
    name: str
    size: int = {i}

    def label(self) -> str:
        label = {name}
        if self.size > 0:
            label = f"{{label}} ({{self.size}})"
        return label
"#
                )
            });
            format!(
                r#"from dataclasses import dataclass


def foo(name: str) -> str:
    return name.strip().title()
{classes}"#
            )
        },
        &[
            (PREPARE_RENAME, 1),
            (RENAME, 6),
            (REFERENCES, 6),
            (HIGHLIGHTS, 6),
        ],
    );
}

criterion_group!(
    benches,
    reassigned_import,
    overload_chain,
    overload_parameter,
    pytest_fixture,
    global_statements,
    ordinary_file,
);
