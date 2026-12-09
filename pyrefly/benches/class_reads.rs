/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! What recording a module's dependencies on the classes of another module costs.
//!
//! A transaction that tracks dependencies records, for each module that a module reads from,
//! which keys, fields and synthesized fields of which classes it read. Attribute lookup reads the
//! synthesized fields of every class of the receiver's MRO that it passes, by name, so a module
//! that reads many attributes through a deep hierarchy records many distinct reads of one module.
//!
//! The project here is one module `base` with a chain of `DEPTH` classes, each declaring
//! `FIELDS` attributes, and one module `user` that reads every attribute of an instance of the
//! last class. The measured part is checking `user`, with `base` already solved, so the time is
//! that of solving `user` and recording its dependencies. Two sizes show how it scales with the
//! number of reads.
//!
//! ```text
//! buck2 run @fbcode//mode/opt fbcode//pyrefly/pyrefly:class_reads_bench -- --bench
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use criterion::BatchSize;
use criterion::BenchmarkId;
use criterion::Criterion;
use criterion::criterion_group;
use criterion::criterion_main;
use dupe::Dupe;
use pyrefly::library::library::library::library::FileContents;
use pyrefly::library::library::library::library::Require;
use pyrefly::library::library::library::library::State;
use pyrefly_build::handle::Handle;
use pyrefly_build::source_db::map_db::MapDatabase;
use pyrefly_config::config::ConfigFile;
use pyrefly_config::finder::ConfigFinder;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::sys_info::PythonPlatform;
use pyrefly_python::sys_info::PythonVersion;
use pyrefly_util::arc_id::ArcId;
use pyrefly_util::thread_pool::ThreadCount;
use pyrefly_util::timer::set_timing_enabled;

/// The classes of `base`, each a subclass of the one before, with the attributes each declares.
fn base_source(depth: usize, fields: usize) -> String {
    let mut out = String::new();
    for class in 0..depth {
        match class {
            0 => out.push_str("class C0:\n"),
            _ => out.push_str(&format!("class C{class}(C{}):\n", class - 1)),
        }
        for field in 0..fields {
            out.push_str(&format!("    a{class}_{field}: int = 0\n"));
        }
    }
    out
}

/// A function that reads every attribute of an instance of the last class of `base`.
fn user_source(depth: usize, fields: usize) -> String {
    let mut out = format!(
        "from base import C{}\n\ndef read(x: C{}) -> int:\n    total = 0\n",
        depth - 1,
        depth - 1
    );
    for class in 0..depth {
        for field in 0..fields {
            out.push_str(&format!("    total += x.a{class}_{field}\n"));
        }
    }
    out.push_str("    return total\n");
    out
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(format!("/synthetic/{name}.py"))
}

/// A `State` over the two modules, and their handles.
fn project() -> (State, Handle, Handle) {
    set_timing_enabled(false);
    let mut config = ConfigFile::default();
    config.python_environment.python_version = Some(PythonVersion::default());
    config.python_environment.python_platform = Some(PythonPlatform::default());
    config.python_environment.site_package_path = Some(Vec::new());
    let mut sourcedb = MapDatabase::new(config.get_sys_info());
    for name in ["base", "user"] {
        sourcedb.insert(ModuleName::from_str(name), ModulePath::memory(path(name)));
    }
    config.source_db = Some(ArcId::new(Box::new(sourcedb)));
    config.interpreters.skip_interpreter_query = true;
    config.configure();
    let sys_info = config.get_sys_info();
    let handle = |name: &str| {
        Handle::new(
            ModuleName::from_str(name),
            ModulePath::memory(path(name)),
            sys_info.dupe(),
        )
    };
    let (base, user) = (handle("base"), handle("user"));
    let state = State::new(
        ConfigFinder::new_constant(ArcId::new(config)),
        ThreadCount::Inline,
    );
    (state, base, user)
}

fn class_reads(c: &mut Criterion) {
    let mut group = c.benchmark_group("class_reads");
    group.sample_size(20);
    for (depth, fields) in [(8, 32), (16, 64)] {
        let (state, base, user) = project();
        let memory = vec![
            (
                path("base"),
                Some(Arc::new(FileContents::from_source(base_source(
                    depth, fields,
                )))),
            ),
            (
                path("user"),
                Some(Arc::new(FileContents::from_source(user_source(
                    depth, fields,
                )))),
            ),
        ];
        group.bench_function(
            BenchmarkId::from_parameter(format!("{depth}x{fields}")),
            |b| {
                b.iter_batched_ref(
                    || {
                        let mut transaction =
                            state.new_committable_transaction(Require::Exports, None);
                        transaction.as_mut().set_memory(memory.clone());
                        transaction
                            .as_mut()
                            .run(&[base.dupe()], Require::Errors, None);
                        transaction
                    },
                    |transaction| {
                        transaction
                            .as_mut()
                            .run(&[user.dupe()], Require::Errors, None)
                    },
                    BatchSize::PerIteration,
                );
            },
        );
    }
    group.finish();
}

criterion_group!(benches, class_reads);
criterion_main!(benches);
