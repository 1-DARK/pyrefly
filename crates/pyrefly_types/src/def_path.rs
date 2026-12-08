/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Ids of the definitions in a module that stay the same across edits that do not touch the
//! definitions.

use std::cmp::Ordering;
use std::fmt;
use std::fmt::Debug;

use dupe::Dupe;
use parse_display::Display;
use pyrefly_derive::TypeEq;
use pyrefly_derive::TypeOrd;
use pyrefly_derive::Visit;
use pyrefly_derive::VisitMut;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::qname::QName;
use xxhash_rust::xxh64::Xxh64;

/// A hash of the path of a definition: for each class or function that encloses it, and then for
/// the definition itself, the name and which of the definitions with that name in the same scope
/// it is, in source order, whatever their kinds. For example, the second `C` in `class A: class C`
/// followed by `class C` has the path `A` 0, `C` 1. The path of a definition extends the path of
/// its scope, which seeds the hash of its own name and index.
///
/// The hash is xxh64, a fixed algorithm, so that a path and the ids made from it depend only on
/// the names and indices, and not on the platform or the version of Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DefPath(u64);

impl DefPath {
    /// The path of a module's top level, which the paths of its top-level definitions extend.
    pub fn top_level() -> Self {
        Self(0)
    }

    /// This path followed by the definition named `name` that is the definition at `index` among
    /// the definitions with that name in this scope.
    pub fn child(self, name: &str, index: u32) -> Self {
        let mut hasher = Xxh64::new(self.0);
        hasher.update(name.as_bytes());
        hasher.update(&index.to_le_bytes());
        Self(hasher.digest())
    }
}

/// Compares two definitions, each given by its module, qualified name and own index, by what
/// identifies them: their names, then their modules, then their paths, which are the name and index
/// of each class or function that encloses them, outermost first, and then their own names and
/// indices (see `DefPath`). The names are read from the modules of the definitions, and hashes are
/// never compared, so a recheck orders definitions as a fresh check does.
pub(crate) fn cmp_defs(x: (ModuleKey, &QName, u32), y: (ModuleKey, &QName, u32)) -> Ordering {
    fn path(qname: &QName, index: u32) -> Vec<(&str, u32)> {
        let mut path = qname.parent().path(qname.module());
        path.push((qname.id().as_str(), index));
        path
    }
    let ((x_module, x_qname, x_index), (y_module, y_qname, y_index)) = (x, y);
    x_qname
        .id()
        .cmp(y_qname.id())
        .then_with(|| x_module.cmp(&y_module))
        .then_with(|| path(x_qname, x_index).cmp(&path(y_qname, y_index)))
}

/// The number of bits of an id that hold the hash of a definition, at the bottom of a `u64`. Two of
/// the `n` definitions of one kind in a module share a hash with probability about `n² / 2^53`.
const HASH_BITS: u32 = 52;

/// The number of bits of an id, above the hash, that tell apart the definitions of a module whose
/// hashes are equal. More than `1 << DISAMBIGUATOR_BITS` definitions sharing one hash happens with
/// probability below `n^17 / 2^832`, so only a crafted module can run out of numbers.
const DISAMBIGUATOR_BITS: u32 = 4;

/// The number of bits of an id. The byte above them holds the tag of a `TaggedDefId`.
const ID_BITS: u32 = HASH_BITS + DISAMBIGUATOR_BITS;

const HASH_MASK: u64 = (1 << HASH_BITS) - 1;
const ID_MASK: u64 = (1 << ID_BITS) - 1;

const _: () = assert!(ID_BITS + u8::BITS == u64::BITS);

/// The id of a definition among the definitions of one kind in its module: the hash of the
/// definition's path, and a number that tells it apart from the earlier definitions of the module
/// whose hash is the same, which is almost always 0.
///
/// Only renaming the definition or a scope that encloses it, or adding or removing an earlier
/// definition with the same name in one of those scopes, changes the id, so an edit elsewhere in
/// the module keeps the identity of every definition, and does not recheck the modules that use
/// them. No id depends on another definition, unless their hashes are equal.
#[derive(Clone, Copy, Dupe, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[derive(Display, Visit, VisitMut, TypeEq, TypeOrd)]
pub(crate) struct DefId(u64);

impl Debug for DefId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl DefId {
    /// The id of the definition of `path`, if no earlier definition of its module has the same
    /// hash (see `disambiguate`).
    pub(crate) fn new(path: DefPath) -> Self {
        Self(path.0 & HASH_MASK)
    }

    /// The id of this definition given which ids the earlier definitions of its module of the same
    /// kind have taken: the first number of its hash that no earlier definition has. So the ids of
    /// a module are distinct, and an id depends only on its definition and on the definitions whose
    /// hash is the same.
    ///
    /// Panics if all the numbers of the hash are taken.
    pub(crate) fn disambiguate(self, taken: impl Fn(Self) -> bool) -> Self {
        let hash = self.0 & HASH_MASK;
        (0..1 << DISAMBIGUATOR_BITS)
            .map(|number| Self(hash | (number << HASH_BITS)))
            .find(|id| !taken(*id))
            .unwrap_or_else(|| {
                panic!(
                    "more than {} definitions of one kind in a module have the hash {hash:#x}",
                    1 << DISAMBIGUATOR_BITS
                )
            })
    }
}

/// A `DefId` and a byte of data, packed into one `u64`.
#[derive(Clone, Copy, Dupe, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TaggedDefId(u64);

impl TaggedDefId {
    pub(crate) fn new(id: DefId, tag: u8) -> Self {
        Self(id.0 | (u64::from(tag) << ID_BITS))
    }

    pub(crate) fn id(self) -> DefId {
        DefId(self.0 & ID_MASK)
    }

    pub(crate) fn tag(self) -> u8 {
        (self.0 >> ID_BITS) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(name: &str, index: u32) -> DefPath {
        DefPath::top_level().child(name, index)
    }

    /// Ids must not change between runs, toolchains or platforms.
    #[test]
    fn test_ids_are_fixed() {
        assert_eq!(
            [
                DefId::new(top("C", 0)).0,
                DefId::new(top("C", 1)).0,
                DefId::new(top("f", 0).child("C", 0)).0,
            ],
            [0x3_ff78_e522_b916, 0x4_ca1c_d491_a699, 0xd_4598_fd8d_87c1]
        );
    }

    #[test]
    fn test_names_split_differently_make_different_paths() {
        assert_ne!(top("ab", 0).child("c", 0), top("a", 0).child("bc", 0));
    }

    /// A function `f` in the first definition named `A` and one in the second are different
    /// definitions, whatever the kinds of the two `A`s.
    #[test]
    fn test_indices_of_enclosing_scopes_make_different_paths() {
        assert_ne!(top("A", 0).child("f", 0), top("A", 1).child("f", 0));
    }

    /// Definitions whose hashes are equal are numbered in order, without moving any other id.
    #[test]
    fn test_definitions_with_one_hash_are_numbered() {
        let (c, d) = (DefId::new(top("C", 0)), DefId::new(top("D", 0)));
        let mut taken = Vec::new();
        let mut push = |id: DefId| {
            let id = id.disambiguate(|id| taken.contains(&id));
            taken.push(id);
            id
        };
        assert_eq!(push(c), c);
        assert_eq!(push(d), d);
        let c1 = push(c);
        let d1 = push(d);
        assert!(c1 != c && d1 != d && c1 != d1);
        // The number goes in its own bits, which leaves the hash alone.
        assert_eq!(c1.0, c.0 | (1 << HASH_BITS));
        assert_eq!(c1.disambiguate(|id| id == c), c1);
    }

    #[test]
    #[should_panic(expected = "more than 16 definitions of one kind in a module have the hash")]
    fn test_definitions_beyond_the_numbers_panic() {
        DefId::new(top("C", 0)).disambiguate(|_| true);
    }

    #[test]
    fn test_tag_and_id_are_kept_apart() {
        let id = DefId::new(top("C", 0)).disambiguate(|id| id.0 >> HASH_BITS < 15);
        for tag in [0, 1, u8::MAX] {
            let tagged = TaggedDefId::new(id, tag);
            assert_eq!(tagged.id(), id);
            assert_eq!(tagged.tag(), tag);
        }
    }
}
