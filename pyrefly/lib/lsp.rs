/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

pub(crate) mod module_helpers;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod non_wasm;
pub(crate) mod wasm;
