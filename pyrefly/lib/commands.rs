/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

pub(crate) mod all;
pub(crate) mod bazel_check;
pub(crate) mod buck_check;
pub(crate) mod check;
pub(crate) mod config_finder;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod coverage;
pub(crate) mod dump_config;
pub(crate) mod files;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod infer;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod init;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod lsp;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod query;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod stubgen;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod suppress;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod tsp;
#[cfg(not(target_arch = "wasm32"))]
pub mod util;
