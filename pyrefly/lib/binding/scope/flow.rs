/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! A scope's flow state: every name's entry on the path being walked, in a dense array indexed by
//! the name's id in the scope.

use std::mem;

use pyrefly_graph::index::Idx;
use ruff_python_ast::name::Name;
use starlark_map::Hashed;
use starlark_map::small_map::SmallMap;
use starlark_map::small_set::SmallSet;

use crate::binding::binding::Key;
use crate::binding::bindings::InitializationStatus;
use crate::binding::narrow::ExcludedNonePairs;
use crate::binding::scope::FlowInfo;
use crate::binding::scope::GuardedInitialization;

/// A name's index in its scope's flow state, assigned when the scope first writes the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct NameId(u32);

impl NameId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// The facts about a path that are not about a name.
#[derive(Debug, Clone, Default)]
pub(super) struct PathFacts {
    /// Pairs for which the path excludes both values being `None`.
    pub(super) excluded_none_pairs: ExcludedNonePairs,
    /// Attribute initialization has no type to merge and needs no Phi bindings.
    /// An absent entry means the attribute is not initialized on this path.
    pub(super) instance_attribute_initialization: SmallMap<Name, InitializationStatus>,
    /// Names that are initialized whenever a test of another name holds.
    pub(super) guarded_initializations: Vec<GuardedInitialization>,
    /// Whether control flow has terminated on this path.
    ///
    /// We continue to analyze the rest of the code after a path terminates, but we don't include
    /// terminated paths when merging after loops and branches.
    pub(super) has_terminated: bool,
    /// Whether any path that terminated this one did so by raising. Only those can be swallowed
    /// by an enclosing `with`. Meaningless unless `has_terminated`.
    pub(super) terminated_by_raise: bool,
    /// Set in a subset of the cases where `has_terminated` is set; it is more conservative so it
    /// can be used for error reporting. Static tests like `sys.version_info` don't exclude
    /// branches at runtime, since the program may execute in different environments, and
    /// `with` blocks may swallow exceptions.
    pub(super) is_definitely_unreachable: bool,
    /// A key that solves to `Never` when control cannot leave this path normally, if any:
    /// usually the last `Binding::StmtExpr`, which may be a `NoReturn` call, or a binding
    /// wrapping it, such as the `Binding::BranchEnd` of an `if` suite that its test makes dead.
    /// Used to check for type-based termination at solve time.
    pub(super) last_stmt_expr: Option<Idx<Key>>,
    /// The name of the function defined by the immediately preceding statement on this path,
    /// and whether it was decorated with `@overload`.
    pub(super) last_func_def: Option<(Name, bool)>,
}

/// A copy of a path: its names' entries, by id, and its facts.
#[derive(Debug, Clone, Default)]
pub(super) struct Flow {
    pub(super) entries: Vec<Option<FlowInfo>>,
    pub(super) facts: PathFacts,
}

impl Flow {
    pub(super) fn get(&self, id: NameId) -> Option<&FlowInfo> {
        self.entries.get(id.index())?.as_ref()
    }

    pub(super) fn get_mut(&mut self, id: NameId) -> Option<&mut FlowInfo> {
        self.entries.get_mut(id.index())?.as_mut()
    }

    pub(super) fn set(&mut self, id: NameId, info: FlowInfo) {
        if self.entries.len() <= id.index() {
            self.entries.resize(id.index() + 1, None);
        }
        self.entries[id.index()] = Some(info);
    }

    /// The names with an entry, by id, and their entries.
    pub(super) fn iter(&self) -> impl Iterator<Item = (NameId, &FlowInfo)> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, info)| Some((NameId(i as u32), info.as_ref()?)))
    }
}

/// The flow state of one scope (see the module documentation).
#[derive(Debug, Clone, Default)]
pub(super) struct ScopeFlow {
    names: SmallSet<Name>,
    slots: Vec<Option<FlowInfo>>,
    pub(super) facts: PathFacts,
}

impl ScopeFlow {
    pub(super) fn reserve(&mut self, additional: usize) {
        self.names.reserve(additional);
        self.slots.reserve(additional);
    }

    pub(super) fn id(&self, name: Hashed<&Name>) -> Option<NameId> {
        self.names
            .get_index_of_hashed(name)
            .map(|i| NameId(i as u32))
    }

    /// The id of a name, giving it one if the scope has not written it before.
    pub(super) fn intern(&mut self, name: Hashed<&Name>) -> NameId {
        if let Some(id) = self.id(name) {
            return id;
        }
        self.names.insert_hashed_unique_unchecked(name.cloned());
        NameId((self.names.len() - 1) as u32)
    }

    pub(super) fn name(&self, id: NameId) -> &Name {
        self.names
            .get_index(id.index())
            .expect("a name id indexes its scope's names")
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = NameId> + use<> {
        (0..self.names.len() as u32).map(NameId)
    }

    /// A name's entry on the current path.
    pub(super) fn get(&self, id: NameId) -> Option<&FlowInfo> {
        self.slots.get(id.index())?.as_ref()
    }

    pub(super) fn write(&mut self, id: NameId, info: Option<FlowInfo>) {
        if self.slots.len() <= id.index() {
            self.slots.resize(id.index() + 1, None);
        }
        self.slots[id.index()] = info;
    }

    /// A copy of the current path.
    pub(super) fn snapshot(&self) -> Flow {
        Flow {
            entries: self.slots.clone(),
            facts: self.facts.clone(),
        }
    }

    /// Take the current path, leaving it empty.
    pub(super) fn take(&mut self) -> Flow {
        Flow {
            entries: mem::take(&mut self.slots),
            facts: mem::take(&mut self.facts),
        }
    }

    /// Make `flow` the current path.
    pub(super) fn restore(&mut self, flow: Flow) {
        self.slots = flow.entries;
        self.facts = flow.facts;
    }

    /// The entries of the names in this scope at its end, in the order the scope first wrote
    /// them.
    pub(super) fn final_entries(&self) -> impl Iterator<Item = (&Name, &FlowInfo)> {
        self.names
            .iter()
            .zip(&self.slots)
            .filter_map(|(name, slot)| Some((name, slot.as_ref()?)))
    }

    /// A name's entry, for a reader at the end of the scope.
    pub(super) fn final_entry(&self, name: Hashed<&Name>) -> Option<&FlowInfo> {
        self.get(self.id(name)?)
    }

    /// Whether the current path has an entry for the name.
    pub(super) fn contains(&self, name: Hashed<&Name>) -> bool {
        self.final_entry(name).is_some()
    }
}
