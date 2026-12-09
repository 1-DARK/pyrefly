/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Warm `textDocument/rename` latency against a fully indexed PyTorch checkout.
//! Each target exercises one kind of cross-file rename. Setup and indexing happen
//! in the first selected target, and a first rename of each target happens before
//! Criterion measures it, so each sample measures only an end-to-end rename
//! request on a warm server. Targets that a filter excludes cost nothing.

use std::cell::Cell;
use std::hint::black_box;
use std::time::Duration;

use criterion::Criterion;
use criterion::criterion_group;
use lsp_types::RenameRequest;
use lsp_types::Uri;
use pyrefly::library::library::library::library::IndexingMode;
use pyrefly::library::library::library::library::LspArgs;
use pyrefly_lsp_test::object_model::InitializeSettings;
use pyrefly_lsp_test::object_model::LspInteraction;
use pyrefly_lsp_test::object_model::LspInteractionArgs;
use pyrefly_util::telemetry::NoTelemetry;
use pyrefly_util::thread_pool::ThreadCount;
use serde_json::json;

use crate::common::lsp_args;
use crate::common::pytorch_root_or_skip;

/// Benchmark name, file, and 0-based line and column of the renamed name.
const TARGETS: &[(&str, &str, u32, u32)] = &[
    ("function_def", "torch/nn/functional.py", 1765, 4),
    (
        "module_attribute",
        "torch/nn/modules/activation.py",
        142,
        17,
    ),
    ("overridden_method", "torch/nn/modules/module.py", 525, 4),
    ("override", "torch/nn/modules/linear.py", 45, 8),
    ("stub_class", "torch/nn/parameter.pyi", 4, 6),
    ("constructor_parameter", "torch/nn/modules/linear.py", 97, 8),
    (
        "global_statement",
        "torch/_dynamo/convert_frame.py",
        580,
        11,
    ),
];

/// Sends one rename and returns the number of edits and files it changes.
fn rename(interaction: &LspInteraction, uri: &Uri, line: u32, col: u32) -> (usize, usize) {
    let counts = Cell::new((0, 0));
    interaction
        .client
        .send_request::<RenameRequest>(json!({
            "textDocument": {"uri": uri.to_string()},
            "position": {"line": line, "character": col},
            "newName": "pyrefly_bench_renamed",
        }))
        .expect_response_with(|result| {
            let changes = result
                .and_then(|edit| edit.changes)
                .expect("rename returned no changes");
            counts.set((changes.values().map(Vec::len).sum(), changes.len()));
            black_box(changes);
            true
        })
        .unwrap();
    counts.get()
}

fn rename_bench(c: &mut Criterion) {
    let Some(root) = pytorch_root_or_skip() else {
        return;
    };
    let mut group = c.benchmark_group("pytorch_rename");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(1));
    group.warm_up_time(Duration::from_millis(1));
    let mut interaction = None;
    for &(name, file, line, col) in TARGETS {
        let mut uri = None;
        group.bench_function(name, |b| {
            let interaction = interaction.get_or_insert_with(|| {
                let mut interaction = LspInteraction::new_with_args(LspInteractionArgs {
                    args: LspArgs {
                        indexing_mode: IndexingMode::LazyBlocking,
                        workspace_indexing_limit: usize::MAX,
                        ..lsp_args()
                    },
                    telemetry: Box::new(NoTelemetry),
                    thread_count: ThreadCount::AllThreads,
                    thrift_remapper: None,
                });
                interaction.client.set_message_logging(false);
                interaction
                    .client
                    .set_timeouts(Duration::from_secs(600), Duration::from_secs(1800));
                interaction.set_root(root.clone());
                interaction
                    .initialize(InitializeSettings {
                        workspace_folders: Some(vec![(
                            "pytorch".to_owned(),
                            Uri::from_file_path(&root).unwrap(),
                        )]),
                        configuration: Some(None),
                        ..Default::default()
                    })
                    .unwrap();
                interaction
            });
            let uri = uri.get_or_insert_with(|| {
                interaction.client.did_open(file);
                let uri = Uri::from_file_path(root.join(file)).unwrap();
                let (edits, files) = rename(interaction, &uri, line, col);
                eprintln!("pytorch_rename/{name}: {edits} edits in {files} files");
                uri
            });
            b.iter(|| rename(interaction, uri, line, col));
        });
    }
    group.finish();

    if let Some(interaction) = interaction {
        interaction.shutdown().unwrap();
    }
}

criterion_group!(benches, rename_bench);
