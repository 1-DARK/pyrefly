/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! A scope's flow state: every name's entry on the path being walked, in a dense array, and an
//! undo log of the entries that writes replaced while a fork, a loop or a checkpoint is open.
//!
//! Python's control flow is structured. A branch ends before the fork around it does, so every
//! flow a fork's merge needs is the flow at the fork's start, which is an open mark on the current
//! path, plus what each branch changed since. Both can be recovered from the array and the log:
//! the entry a name had at a mark is the one its first write after the mark replaced. Marks are
//! released in the order opposite to the one they were taken in, and a rollback only returns to
//! the innermost open mark.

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

/// A name's entry on the current path.
#[derive(Debug, Clone, Default)]
struct Slot {
    info: Option<FlowInfo>,
    /// The time of the write that made the entry.
    stamp: u32,
}

/// The entry a write replaced.
#[derive(Debug, Clone)]
struct Undo {
    id: NameId,
    /// The time of the write.
    time: u32,
    old: Slot,
}

/// A point on the current path that a region returns to or compares against: the start of a fork,
/// of a loop, or a checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mark {
    log: usize,
    time: u32,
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

/// What a path changed since a mark: the final entries of the names it wrote, and its facts.
#[derive(Debug, Clone)]
pub(super) struct Delta {
    pub(super) entries: Vec<(NameId, Option<FlowInfo>)>,
    pub(super) facts: PathFacts,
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

    /// The names with an entry, by id, and their entries, to change.
    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (NameId, &mut FlowInfo)> {
        self.entries
            .iter_mut()
            .enumerate()
            .filter_map(|(i, info)| Some((NameId(i as u32), info.as_mut()?)))
    }

    /// The names with an entry, by id, and their entries.
    pub(super) fn iter(&self) -> impl Iterator<Item = (NameId, &FlowInfo)> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, info)| Some((NameId(i as u32), info.as_ref()?)))
    }

    /// The path as a delta that writes every name the scope had when it was copied.
    pub(super) fn into_delta(self) -> Delta {
        Delta {
            entries: self
                .entries
                .into_iter()
                .enumerate()
                .map(|(i, info)| (NameId(i as u32), info))
                .collect(),
            facts: self.facts,
        }
    }
}

/// The flow state of one scope (see the module documentation).
#[derive(Debug, Clone, Default)]
pub(super) struct ScopeFlow {
    names: SmallSet<Name>,
    slots: Vec<Slot>,
    log: Vec<Undo>,
    /// The number of writes so far. Stamps and marks are times.
    time: u32,
    /// The open marks, innermost last. Writes are logged only while one is open.
    marks: Vec<Mark>,
    /// Scratch space for `merge_table`, by name: `u32::MAX` between uses.
    scratch: Vec<u32>,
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
        self.slots.push(Slot::default());
        NameId((self.names.len() - 1) as u32)
    }

    pub(super) fn name(&self, id: NameId) -> &Name {
        self.names
            .get_index(id.index())
            .expect("a name id indexes its scope's names")
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = NameId> + use<> {
        (0..self.slots.len() as u32).map(NameId)
    }

    /// A name's entry on the current path.
    pub(super) fn get(&self, id: NameId) -> Option<&FlowInfo> {
        self.slots[id.index()].info.as_ref()
    }

    fn put(&mut self, id: NameId, slot: Slot) -> Slot {
        mem::replace(&mut self.slots[id.index()], slot)
    }

    pub(super) fn write(&mut self, id: NameId, info: Option<FlowInfo>) {
        self.time += 1;
        let time = self.time;
        let old = self.put(id, Slot { info, stamp: time });
        if !self.marks.is_empty() {
            self.log.push(Undo { id, time, old });
        }
    }

    pub(super) fn mark(&mut self) -> Mark {
        let mark = Mark {
            log: self.log.len(),
            time: self.time,
        };
        self.marks.push(mark);
        mark
    }

    pub(super) fn release(&mut self, mark: Mark) {
        let released = self.marks.pop();
        debug_assert_eq!(released, Some(mark), "marks are released innermost first");
        if self.marks.is_empty() {
            self.log.clear();
        }
    }

    pub(super) fn has_open_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    /// Undo every write since `mark`, which must be the innermost open mark.
    pub(super) fn roll_back(&mut self, mark: Mark) {
        debug_assert_eq!(
            self.marks.last(),
            Some(&mark),
            "a rollback returns to the innermost open mark"
        );
        while self.log.len() > mark.log {
            let undo = self.log.pop().expect("the log is longer than the mark");
            self.put(undo.id, undo.old);
        }
    }

    /// A name's entry at `mark`, an open mark.
    pub(super) fn get_at(&self, mark: Mark, id: NameId) -> Option<&FlowInfo> {
        debug_assert!(self.marks.contains(&mark), "the mark is open");
        let current = &self.slots[id.index()];
        if current.stamp <= mark.time {
            return current.info.as_ref();
        }
        // The name was written since the mark, so its first write since then is in the log.
        self.log[mark.log..]
            .iter()
            .find(|undo| undo.id == id)
            .expect("a name written since an open mark has its first write in the log")
            .old
            .info
            .as_ref()
    }

    /// The names written since `mark`, each once, in the order of their last writes.
    pub(super) fn written_since(&self, mark: Mark) -> impl Iterator<Item = NameId> + '_ {
        debug_assert!(self.marks.contains(&mark), "the mark is open");
        self.log[mark.log..]
            .iter()
            .filter(|undo| self.slots[undo.id.index()].stamp == undo.time)
            .map(|undo| undo.id)
    }

    /// The entry each name written since `mark` had at the mark, in the order of their first
    /// writes. A name's first write since the mark is the one that replaced an entry written no
    /// later than the mark.
    pub(super) fn entries_at(&self, mark: Mark) -> Vec<(NameId, Option<&FlowInfo>)> {
        debug_assert!(self.marks.contains(&mark), "the mark is open");
        self.log[mark.log..]
            .iter()
            .filter(|undo| undo.old.stamp <= mark.time)
            .map(|undo| (undo.id, undo.old.info.as_ref()))
            .collect()
    }

    /// The current entries of the names written since `mark`.
    pub(super) fn snapshot_since(&self, mark: Mark) -> Vec<(NameId, Option<FlowInfo>)> {
        self.written_since(mark)
            .map(|id| (id, self.slots[id.index()].info.clone()))
            .collect()
    }

    /// The current entries of the names written since `mark`, which must be the innermost open
    /// mark, after which the writes are undone.
    pub(super) fn take_since(&mut self, mark: Mark) -> Vec<(NameId, Option<FlowInfo>)> {
        let ids: Vec<NameId> = self.written_since(mark).collect();
        let entries = ids
            .into_iter()
            .map(|id| {
                let stamp = self.slots[id.index()].stamp;
                (id, self.put(id, Slot { info: None, stamp }).info)
            })
            .collect();
        self.roll_back(mark);
        entries
    }

    /// The names a merge of `deltas` visits, in id order, and each delta's entry for each of them
    /// (`None` when the delta lacks the name), row by row: the names the deltas write, and every
    /// name with an entry when `all`.
    pub(super) fn merge_table(
        &mut self,
        deltas: Vec<Vec<(NameId, Option<FlowInfo>)>>,
        all: bool,
    ) -> (Vec<NameId>, Vec<Option<Option<FlowInfo>>>) {
        self.scratch.resize(self.slots.len(), u32::MAX);
        let mut ids = Vec::new();
        let mut visit = |scratch: &mut Vec<u32>, id: NameId| {
            if scratch[id.index()] == u32::MAX {
                scratch[id.index()] = 0;
                ids.push(id);
            }
        };
        for delta in &deltas {
            for (id, _) in delta {
                visit(&mut self.scratch, *id);
            }
        }
        if all {
            for (i, slot) in self.slots.iter().enumerate() {
                if slot.info.is_some() {
                    visit(&mut self.scratch, NameId(i as u32));
                }
            }
        }
        ids.sort_unstable();
        for (row, id) in ids.iter().enumerate() {
            self.scratch[id.index()] = row as u32;
        }
        let width = deltas.len();
        let mut table = vec![None; ids.len() * width];
        for (column, delta) in deltas.into_iter().enumerate() {
            for (id, info) in delta {
                table[self.scratch[id.index()] as usize * width + column] = Some(info);
            }
        }
        for id in &ids {
            self.scratch[id.index()] = u32::MAX;
        }
        (ids, table)
    }

    /// Write the entries of `flow` that differ from the current path's.
    pub(super) fn write_entries(&mut self, flow: &Flow) {
        for i in 0..self.slots.len() {
            let id = NameId(i as u32);
            let target = flow.get(id);
            let unchanged = match (self.slots[i].info.as_ref(), target) {
                (Some(current), Some(target)) => current.is_unchanged_from(target),
                (current, target) => current.is_none() && target.is_none(),
            };
            if !unchanged {
                self.write(id, target.cloned());
            }
        }
    }

    /// The entries at `mark`, an open mark.
    pub(super) fn snapshot_at(&self, mark: Mark) -> Vec<Option<FlowInfo>> {
        self.ids()
            .map(|id| self.get_at(mark, id).cloned())
            .collect()
    }

    /// A copy of the current path.
    pub(super) fn snapshot(&self) -> Flow {
        Flow {
            entries: self.slots.iter().map(|slot| slot.info.clone()).collect(),
            facts: self.facts.clone(),
        }
    }

    /// The entries of the names in this scope at its end, in the order the scope first wrote
    /// them.
    pub(super) fn final_entries(&self) -> impl Iterator<Item = (&Name, &FlowInfo)> {
        debug_assert!(
            self.marks.is_empty(),
            "no mark is open at the end of a scope"
        );
        self.names
            .iter()
            .zip(&self.slots)
            .filter_map(|(name, slot)| Some((name, slot.info.as_ref()?)))
    }

    /// A name's entry, for a reader at the end of the scope.
    pub(super) fn final_entry(&self, name: Hashed<&Name>) -> Option<&FlowInfo> {
        self.slots[self.id(name)?.index()].info.as_ref()
    }

    /// Whether the current path has an entry for the name.
    pub(super) fn contains(&self, name: Hashed<&Name>) -> bool {
        self.id(name)
            .is_some_and(|id| self.slots[id.index()].info.is_some())
    }
}
