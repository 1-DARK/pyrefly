/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Represent a value that has already been hashed.
//! Originally from the `starlark_map` crate, but modified to work with u64 hash.

use std::fmt::Debug;
use std::fmt::Display;
use std::hash::Hash;
use std::hash::Hasher;
use std::ops::Deref;

use dupe::Dupe;
use starlark_map::StarlarkHasher;

/// A key and its hash.
#[derive(PartialEq, Eq, Debug, Clone, Copy, Dupe)]
pub(crate) struct WithHash<K> {
    hash: u64,
    key: K,
}

impl<K: Default + Hash> Default for WithHash<K> {
    fn default() -> Self {
        Self::new(K::default())
    }
}

// We deliberately know that this is a hash and value, so our Eq/Hash are fine
#[allow(clippy::derived_hash_with_manual_eq)]
impl<K> Hash for WithHash<K> {
    fn hash<S: Hasher>(&self, state: &mut S) {
        // Only hash the hash, not the key.
        self.hash.hash(state)
    }
}

impl<K> Deref for WithHash<K> {
    type Target = K;

    fn deref(&self) -> &Self::Target {
        &self.key
    }
}

impl<K: Display> Display for WithHash<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.key.fmt(f)
    }
}

impl<K: PartialOrd> PartialOrd for WithHash<K> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.key.partial_cmp(&other.key)
    }
}

impl<K: Ord> Ord for WithHash<K> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key.cmp(&other.key)
    }
}

impl<K> WithHash<K> {
    /// Create a new [`WithHash`] value using the [`Hash`] of the key.
    pub(crate) fn new(key: K) -> Self
    where
        K: Hash,
    {
        // We use the Starlark hasher because it's faster than the default
        let mut hasher = StarlarkHasher::default();
        key.hash(&mut hasher);
        WithHash::new_unchecked(hasher.finish(), key)
    }

    /// Directly create a new [`WithHash`] using a given hash value.
    /// If the hash does not correspond to the key, its will cause issues.
    pub(crate) fn new_unchecked(hash: u64, key: K) -> Self {
        WithHash { hash, key }
    }

    /// Get the underlying key.
    pub(crate) fn key(&self) -> &K {
        &self.key
    }

    /// Get the underlying key taking ownership.
    pub(crate) fn into_key(self) -> K {
        self.key
    }

    /// Get the underlying hash.
    pub(crate) fn hash(&self) -> u64 {
        self.hash
    }
}
