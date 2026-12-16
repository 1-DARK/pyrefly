/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

mod active_environment;
mod conda;
#[cfg(target_os = "linux")]
mod discovery;
#[expect(
    clippy::module_inception,
    reason = "environment is both the module group and public API"
)]
pub mod environment;
#[cfg(not(target_arch = "wasm32"))]
mod interpreter_query;
pub mod interpreters;
pub(crate) mod pixi;
pub mod script;
pub(crate) mod venv;
