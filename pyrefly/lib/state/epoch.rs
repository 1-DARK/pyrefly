/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use dupe::Dupe;

#[derive(Debug, Clone, Dupe, Copy, PartialEq, Eq)]
pub(crate) struct Epoch(u32);

impl Epoch {
    pub(crate) fn zero() -> Self {
        Self(0)
    }

    pub(crate) fn next(&mut self) {
        self.0 += 1;
    }

    pub(crate) fn as_u32(self) -> u32 {
        self.0
    }

    pub(crate) fn from_u32(v: u32) -> Self {
        Self(v)
    }
}

/// Invariant: checked >= computed >= changed
///
/// Whenever we confirm this data is up to date, we bump checked.
/// If to do so, we have to recompute everything, we bump computed.
/// If when computing it we change the data, we bump changed.
///
/// If A depends on B, and A.computed < B.changed, then A is stale.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Epochs {
    /// The point at which we have validated that everything is correct.
    pub(crate) checked: Epoch,
    /// The point at which we last computed everything.
    pub(crate) computed: Epoch,
}

#[derive(Debug)]
pub(crate) struct AtomicEpoch(AtomicU32);

impl AtomicEpoch {
    pub(crate) fn new(epoch: Epoch) -> Self {
        Self(AtomicU32::new(epoch.0))
    }

    pub(crate) fn load(&self) -> Epoch {
        Epoch(self.0.load(Ordering::Acquire))
    }

    pub(crate) fn store(&self, epoch: Epoch) {
        self.0.store(epoch.0, Ordering::Release);
    }
}
