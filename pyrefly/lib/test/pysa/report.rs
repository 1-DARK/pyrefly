/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::slice;

use capnp::message::ReaderOptions;
use pretty_assertions::assert_eq;
use pyrefly_config::config::ConfigFile;
use pyrefly_python::module_path::ModulePath;
use pyrefly_util::thread_pool::TEST_THREAD_COUNT;
use serde::Deserialize;
use serde::de::IgnoredAny;
use starlark_map::small_map::SmallMap;
use tempfile::TempDir;

use crate::commands::config_finder::default_config_finder;
use crate::error::error::Error;
use crate::lsp::non_wasm::module_helpers::handle_from_module_path;
use crate::module::bundled::BundledStub;
use crate::module::typeshed::typeshed;
use crate::report::pysa::PysaFormat;
use crate::report::pysa::PysaReporter;
use crate::report::pysa::pysa_report_capnp::expression_callees;
use crate::report::pysa::pysa_report_capnp::module_call_graphs;
use crate::report::pysa::write_project_file;
use crate::state::require::Require;
use crate::state::state::State;

/// A module with several entries in every map of its report: functions, classes, globals,
/// decorators, class fields, calls, expressions and functions passed as arguments.
const CODE: &str = r#"
def deco_a(f):
    return f

def deco_b(f):
    return f

@deco_a
@deco_b
def foo(x: int) -> int:
    return x + 1

def bar(y: int) -> int:
    return foo(y) * 2

def baz(f, g):
    return f(1) + g(2)

def qux() -> int:
    return baz(foo, bar) + baz(bar, foo)

@deco_a
@deco_b
class A:
    a = 1
    b = 2
    c = 3
    d = 4

    def m(self) -> int:
        return self.a + self.b

    def n(self) -> int:
        return self.m() + foo(self.c) + bar(self.d)

class B(A):
    e = 5

    def m(self) -> int:
        return bar(self.e)

g1 = foo(1)
g2 = bar(2)
g3 = A()
g4 = B()
g5 = qux()
"#;

/// The report of the project files `files` in `format`, written to a new temporary directory: the
/// contents of every file but the bundled stubs, which the report copies as they are, by path
/// relative to that directory.
fn write_report(files: &[PathBuf], format: PysaFormat) -> BTreeMap<PathBuf, Vec<u8>> {
    let temp_dir = TempDir::new().unwrap();
    let report_directory = temp_dir.path();
    let state = State::new(default_config_finder(None), TEST_THREAD_COUNT);
    let handles = files
        .iter()
        .map(|file| handle_from_module_path(&state, ModulePath::filesystem(file.clone())))
        .collect::<Vec<_>>();
    let mut transaction = state.new_transaction(Require::Everything, None);
    transaction.set_pysa_reporter(Some(
        PysaReporter::new(report_directory, &handles, format).unwrap(),
    ));
    transaction.run(&handles, Require::Everything, None);
    let reporter = transaction.take_pysa_reporter().unwrap();
    write_project_file(&reporter, &transaction, &handles, &Vec::<Error>::new()).unwrap();

    let mut contents = BTreeMap::new();
    for directory in ["", "definitions", "type_of_expressions", "call_graphs"] {
        for entry in fs::read_dir(report_directory.join(directory)).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let bytes = fs::read(&path).unwrap();
                contents.insert(
                    path.strip_prefix(report_directory).unwrap().to_owned(),
                    bytes,
                );
            }
        }
    }
    contents
}

/// Two runs write the same report, byte for byte: every map of the report keeps the order in which
/// the walk over the module fills it, which is the same on every run. The two projects have
/// different Python versions, so the report lists two `builtins` modules.
#[test]
fn test_report_is_the_same_on_every_run() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();
    for (project, python_version) in [("a", "3.12"), ("b", "3.13")] {
        fs::create_dir_all(root.join(project)).unwrap();
        fs::write(
            root.join(project).join(ConfigFile::PYREFLY_FILE_NAME),
            format!("python-version = \"{python_version}\"\nskip-interpreter-query = true\n"),
        )
        .unwrap();
        fs::write(root.join(project).join("main.py"), CODE).unwrap();
    }
    let files = [
        root.join("a").join("main.py"),
        root.join("b").join("main.py"),
    ];
    for format in [PysaFormat::Json, PysaFormat::Capnp] {
        let first = write_report(&files, format);
        let second = write_report(&files, format);
        assert_eq!(
            first.keys().collect::<Vec<_>>(),
            second.keys().collect::<Vec<_>>()
        );
        for (path, contents) in &first {
            assert!(
                second[path] == *contents,
                "{format:?} report file `{}` differs between two runs",
                path.display()
            );
        }
    }
}

/// The entries of a call graph and the higher-order parameters of a call are in the order of the
/// code. A hash map without random keys would give the same order on every run of one build, so
/// comparing two runs doesn't show whether the order is that of the code.
#[test]
fn test_call_graph_is_in_source_order() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();
    fs::write(
        root.join(ConfigFile::PYREFLY_FILE_NAME),
        "skip-interpreter-query = true\n",
    )
    .unwrap();
    let file = root.join("main.py");
    fs::write(
        &file,
        r#"
def foo(*args):
    pass

def bar():
    foo(foo, foo, foo, foo)
    foo()
    foo()
    foo()
    foo()
    foo()
"#,
    )
    .unwrap();
    let write_call_graphs = |format, file_suffix: &str| {
        write_report(slice::from_ref(&file), format)
            .into_iter()
            .find(|(path, _)| {
                path.starts_with("call_graphs") && path.to_str().unwrap().ends_with(file_suffix)
            })
            .unwrap()
            .1
    };
    // The keys of the call graph of `bar`, and of the higher-order parameters of its first call.
    let expressions = [
        "6:5-6:28",
        "6:9-6:12|identifier|foo",
        "6:14-6:17|identifier|foo",
        "6:19-6:22|identifier|foo",
        "6:24-6:27|identifier|foo",
        "7:5-7:10",
        "8:5-8:10",
        "9:5-9:10",
        "10:5-10:10",
        "11:5-11:10",
    ];
    let parameters = [0, 1, 2, 3];

    // A `SmallMap` keeps the entries in the order of the report.
    #[derive(Deserialize)]
    struct ModuleCallGraphs {
        call_graphs: SmallMap<String, SmallMap<String, Callees>>,
    }
    #[derive(Deserialize)]
    enum Callees {
        Call {
            #[serde(default)]
            higher_order_parameters: SmallMap<u32, IgnoredAny>,
        },
        Identifier(IgnoredAny),
    }
    let json = write_call_graphs(PysaFormat::Json, "-main.json");
    let module: ModuleCallGraphs = serde_json::from_slice(&json).unwrap();
    let entries = module.call_graphs.get("F:1").unwrap();
    assert_eq!(entries.keys().collect::<Vec<_>>(), expressions);
    let Some(Callees::Call {
        higher_order_parameters,
    }) = entries.values().next()
    else {
        panic!("the first entry is a call");
    };
    assert_eq!(
        higher_order_parameters.keys().copied().collect::<Vec<_>>(),
        parameters
    );

    let capnp = write_call_graphs(PysaFormat::Capnp, "-main.capnp.bin");
    let message = capnp::serialize::read_message(capnp.as_slice(), ReaderOptions::new()).unwrap();
    let module = message.get_root::<module_call_graphs::Reader>().unwrap();
    let call_graph = module
        .get_call_graphs()
        .unwrap()
        .iter()
        .find(|call_graph| call_graph.get_function_id().unwrap() == "F:1")
        .unwrap();
    let entries = call_graph.get_entries().unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.get_expression_id().unwrap().to_str().unwrap())
            .collect::<Vec<_>>(),
        expressions
    );
    let expression_callees::Call(call) = entries.get(0).get_callees().unwrap().which().unwrap()
    else {
        panic!("the first entry is a call");
    };
    assert_eq!(
        call.unwrap()
            .get_higher_order_parameters()
            .unwrap()
            .iter()
            .map(|parameter| parameter.get_index())
            .collect::<Vec<_>>(),
        parameters
    );
}

/// A project can have its own modules named like modules of the stdlib. The stdlib's classes still
/// come from typeshed, and so do their refs in the project file.
#[test]
fn test_report_of_a_project_with_its_own_builtins_and_typing() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();
    fs::write(
        root.join(ConfigFile::PYREFLY_FILE_NAME),
        "search-path = [\".\"]\nskip-interpreter-query = true\n",
    )
    .unwrap();
    fs::write(root.join("builtins.py"), "x = 1\n").unwrap();
    fs::write(root.join("typing.py"), "y = 1\n").unwrap();
    fs::write(root.join("main.py"), "import typing\n").unwrap();
    let files = ["main.py", "builtins.py", "typing.py"].map(|file| root.join(file));
    let report = write_report(&files, PysaFormat::Json);

    let project: serde_json::Value =
        serde_json::from_slice(&report[Path::new("pyrefly.pysa.json")]).unwrap();
    for (refs, module, stub) in [
        ("object_class_refs", "builtins", "builtins.pyi"),
        ("dict_class_refs", "builtins", "builtins.pyi"),
        ("typing_mapping_class_refs", "typing", "typing.pyi"),
    ] {
        let refs = project[refs].as_array().unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0]["module_name"], module);
        let module_id = refs[0]["module_id"].to_string();
        assert_eq!(
            project["modules"][module_id]["source_path"],
            serde_json::json!({ "BundledTypeshed": stub }),
        );
    }
    assert_eq!(
        project["builtin_module_ids"],
        serde_json::json!([project["object_class_refs"][0]["module_id"]]),
    );
    assert_eq!(
        project["typing_module_ids"],
        serde_json::json!([project["typing_mapping_class_refs"][0]["module_id"]]),
    );
}

/// With a custom typeshed, the stdlib's classes come from it.
#[test]
fn test_report_with_a_custom_typeshed() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();
    let stdlib_path = root.join("custom_typeshed").join("stdlib");
    fs::create_dir_all(&stdlib_path).unwrap();
    typeshed().unwrap().write(&stdlib_path).unwrap();
    fs::write(
        stdlib_path.join("VERSIONS"),
        pyrefly_bundled::bundled_typeshed_versions(),
    )
    .unwrap();
    fs::write(
        root.join(ConfigFile::PYREFLY_FILE_NAME),
        "typeshed-path = \"custom_typeshed\"\nskip-interpreter-query = true\n",
    )
    .unwrap();
    fs::write(root.join("main.py"), "x = 1\n").unwrap();
    let report = write_report(&[root.join("main.py")], PysaFormat::Json);

    let project: serde_json::Value =
        serde_json::from_slice(&report[Path::new("pyrefly.pysa.json")]).unwrap();
    for (refs, stub) in [
        ("object_class_refs", "builtins.pyi"),
        ("dict_class_refs", "builtins.pyi"),
        ("typing_mapping_class_refs", "typing.pyi"),
    ] {
        let refs = project[refs].as_array().unwrap();
        assert_eq!(refs.len(), 1);
        let module_id = refs[0]["module_id"].to_string();
        let source_path = project["modules"][module_id]["source_path"]["FileSystem"]
            .as_str()
            .unwrap();
        assert!(
            Path::new(source_path).ends_with(Path::new("custom_typeshed/stdlib").join(stub)),
            "{source_path}"
        );
    }
}
