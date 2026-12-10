/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;

use pyrefly_python::module_key::ExactModuleKey;
use pyrefly_types::env::TypeEnv;
use pyrefly_types::tuple::Tuple;
use pyrefly_types::type_alias::TypeAliasData;
use pyrefly_types::type_alias::TypeAliasIndex;
use pyrefly_types::type_alias::TypeAliasRef;
use pyrefly_types::type_alias::TypeAliasStyle;
use pyrefly_types::types::Type;
use starlark_map::Hashed;
use starlark_map::small_map::SmallMap;
use starlark_map::small_set::SmallSet;

use crate::alt::answers::LookupAnswer;
use crate::alt::answers_solver::AnswersSolver;
use crate::alt::solve::AliasExpansionBudget;
use crate::binding::binding::BindingTypeAlias;
use crate::binding::binding::KeyTypeAlias;

const MAX_COMPACT_OUTPUT_STEPS: usize = 65_536;
// The analyzer also combines eager costs at each reference and finishes each row.
#[expect(
    dead_code,
    reason = "used when compact alias retention is activated in the next slice"
)]
const MAX_ANALYSIS_STEPS: usize = 2 * MAX_COMPACT_OUTPUT_STEPS;

type TupleAliasKey = (ExactModuleKey, TypeAliasIndex);

fn compact_alias_key(alias: &TypeAliasRef) -> TupleAliasKey {
    (alias.module_key().exact(), alias.index)
}

pub(crate) fn is_fixed_tuple_leaf(ty: &Type) -> bool {
    match ty {
        Type::ClassType(cls) => {
            cls.targs().is_empty() && !cls.targs().has_instance_specialization()
        }
        Type::None | Type::LiteralString(_) | Type::Literal(_) => true,
        _ => false,
    }
}

pub(crate) enum CompactTuplePart<'a> {
    Tuple(Vec<usize>),
    Leaf(&'a Type),
}

/// Write the same structural entries as the eager tree, reusing the index of each
/// alias rather than visiting all of its paths. The memo belongs to one output table.
#[derive(Default)]
pub(crate) struct CompactTupleIndex(HashMap<TupleAliasKey, usize>);

impl CompactTupleIndex {
    pub(crate) fn emit(
        &mut self,
        env: &dyn TypeEnv,
        root: &TypeAliasRef,
        emit: impl FnMut(CompactTuplePart<'_>) -> usize,
    ) -> Option<usize> {
        self.emit_with_cost(env, root, emit).map(|(index, _)| index)
    }

    fn emit_with_cost(
        &mut self,
        env: &dyn TypeEnv,
        root: &TypeAliasRef,
        emit: impl FnMut(CompactTuplePart<'_>) -> usize,
    ) -> Option<(usize, usize)> {
        self.emit_bounded(
            root,
            |alias| env.raw_monomorphic_alias_body(alias),
            emit,
            MAX_COMPACT_OUTPUT_STEPS,
        )
    }

    fn emit_bounded<'a>(
        &mut self,
        root: &'a TypeAliasRef,
        lookup: impl Fn(&TypeAliasRef) -> Option<&'a Type>,
        emit: impl FnMut(CompactTuplePart<'_>) -> usize,
        limit: usize,
    ) -> Option<(usize, usize)> {
        let mut inserted = Vec::new();
        let result = self.walk(root, lookup, emit, limit, &mut inserted);
        // A failed walk must not make a later occurrence cheaper. Leave memo
        // entries from earlier successful walks alone.
        if result.is_none() {
            for key in inserted {
                self.0.remove(&key);
            }
        }
        result
    }

    fn walk<'a>(
        &mut self,
        root: &'a TypeAliasRef,
        lookup: impl Fn(&TypeAliasRef) -> Option<&'a Type>,
        mut emit: impl FnMut(CompactTuplePart<'_>) -> usize,
        limit: usize,
        inserted: &mut Vec<TupleAliasKey>,
    ) -> Option<(usize, usize)> {
        enum Frame<'a> {
            Alias(&'a TypeAliasRef),
            Body(&'a Type),
            Tuple(usize),
            Record(TupleAliasKey),
        }

        let mut remaining = limit;
        let mut frames = vec![Frame::Alias(root)];
        let mut active = SmallSet::new();
        let mut output = Vec::new();
        while let Some(frame) = frames.pop() {
            remaining = remaining.checked_sub(1)?;
            match frame {
                Frame::Alias(alias) => {
                    let key = compact_alias_key(alias);
                    if let Some(index) = self.0.get(&key) {
                        output.push(*index);
                    } else {
                        if alias.args.is_some()
                            || key.0 != root.module_key().exact()
                            || !active.insert(key)
                        {
                            return None;
                        }
                        let body = lookup(alias)?;
                        frames.push(Frame::Record(key));
                        frames.push(Frame::Body(body));
                    }
                }
                Frame::Body(Type::Tuple(Tuple::Concrete(members))) => {
                    remaining = remaining.checked_sub(members.len())?;
                    frames.push(Frame::Tuple(members.len()));
                    frames.extend(members.iter().rev().map(Frame::Body));
                }
                Frame::Body(Type::UntypedAlias(data))
                    if let TypeAliasData::Ref(alias) = data.as_ref() =>
                {
                    frames.push(Frame::Alias(alias));
                }
                Frame::Body(ty) if is_fixed_tuple_leaf(ty) => {
                    output.push(emit(CompactTuplePart::Leaf(ty)));
                }
                Frame::Body(_) => return None,
                Frame::Tuple(n) => {
                    let args = output.split_off(output.len() - n);
                    output.push(emit(CompactTuplePart::Tuple(args)));
                }
                Frame::Record(key) => {
                    active.shift_remove(&key);
                    let index = *output
                        .last()
                        .expect("alias body emitted before recording it");
                    self.0.insert(key, index);
                    inserted.push(key);
                }
            }
        }
        debug_assert_eq!(output.len(), 1);
        Some((
            output.pop().expect("completed walk emitted a root"),
            limit - remaining,
        ))
    }
}

/// Eager expansion cost of a validated, closed fixed-tuple graph, saturated just
/// above the materialization limits. Saturation never skips validation of edges.
#[derive(Clone, Copy, Debug)]
#[expect(
    dead_code,
    reason = "used when compact alias retention is activated in the next slice"
)]
pub(crate) struct TupleAliasCost {
    nodes: usize,
    depth: usize,
    cold_output_upper_bound: usize,
    cold_output_lower_bound: usize,
}

#[expect(
    dead_code,
    reason = "used when compact alias retention is activated in the next slice"
)]
impl TupleAliasCost {
    const LEAF: Self = Self {
        nodes: 1,
        depth: 0,
        cold_output_upper_bound: 0,
        cold_output_lower_bound: 0,
    };

    fn add_child(&mut self, child: Self) {
        self.nodes = (self.nodes + child.nodes).min(AliasExpansionBudget::MAX_NODES + 1);
        self.depth = self
            .depth
            .max(child.depth + 1)
            .min(AliasExpansionBudget::MAX_DEPTH + 1);
    }

    fn exceeds_eager_budget(self) -> bool {
        self.nodes > AliasExpansionBudget::MAX_NODES || self.depth > AliasExpansionBudget::MAX_DEPTH
    }
}

/// Mark only the borrowed boundaries; visiting a raw body never follows its edges.
pub(crate) fn mark_compact_tuple_refs(ty: &mut Type) {
    match ty {
        Type::UntypedAlias(data) => {
            if let TypeAliasData::Ref(r) = data.as_mut() {
                r.compact_tuple = true;
            }
        }
        Type::Type(inner) => mark_compact_tuple_refs(inner),
        Type::Tuple(Tuple::Concrete(members)) => {
            for member in members {
                mark_compact_tuple_refs(member);
            }
        }
        _ => {}
    }
}

#[expect(
    dead_code,
    reason = "used when compact alias retention is activated in the next slice"
)]
impl<Ans: LookupAnswer> AnswersSolver<'_, '_, Ans> {
    pub(crate) fn tuple_alias_cost(&self, root: TypeAliasIndex) -> Option<TupleAliasCost> {
        enum Step<'a> {
            Alias(TypeAliasIndex),
            Type(&'a Type),
            Finish(usize, Option<TypeAliasIndex>),
            FinishRef(TypeAliasIndex),
        }

        // Cost of walking the raw graph from a cold exporter, not the cost of reading
        // this analyzer's cache. Every raw body pays for its own type nodes and edges,
        // and each distinct dependency adds at most one exported body.
        struct RawBodyCost {
            local: usize,
            children: SmallMap<TypeAliasIndex, TupleAliasCost>,
        }
        let mut bodies: Vec<RawBodyCost> = Vec::new();

        // Work is measured in raw nodes and edges, rather than in their eager copies.
        // An iterative walk lets a long but cheap chain reach the memoized tail.
        let mut remaining = MAX_ANALYSIS_STEPS;
        let mut pending = vec![Step::Alias(root)];
        let mut costs = Vec::new();
        let mut visiting = SmallSet::new();
        let module = self.module().key().exact();
        while let Some(step) = pending.pop() {
            remaining = remaining.checked_sub(1)?;
            match step {
                Step::Alias(index) => {
                    if self.has_active_scc() {
                        return None;
                    }
                    if let Some(cost) = self.current().tuple_alias_cost(index) {
                        costs.push(cost);
                        continue;
                    }
                    if !visiting.insert(index) {
                        return None;
                    }
                    let idx = self
                        .bindings()
                        .key_to_idx_hashed_opt(Hashed::new(&KeyTypeAlias(index)))?;
                    if !matches!(
                        self.bindings().get(idx),
                        BindingTypeAlias::Scoped {
                            has_type_params: false,
                            ..
                        }
                    ) {
                        return None;
                    }
                    tracing::trace!(target: "pyrefly::tuple_alias", ?index, "Analyze raw tuple alias");
                    let (raw, published) = self.force_idx(idx);
                    if !published || self.has_active_scc() || raw.style != TypeAliasStyle::Scoped {
                        return None;
                    }
                    let Type::Type(body) = raw.as_type_ref() else {
                        return None;
                    };
                    // A compact edge must also lead to a raw body that consumers can open cheaply.
                    AliasExpansionBudget::new()
                        .charge(raw.as_type_ref(), 0)
                        .ok()?;
                    if matches!(body.as_ref(), Type::UntypedAlias(_)) {
                        return None;
                    }
                    // Alias lookup and Record frames in the exporter.
                    bodies.push(RawBodyCost {
                        local: 2,
                        children: SmallMap::new(),
                    });
                    pending.push(Step::Finish(1, Some(index)));
                    pending.push(Step::Type(body));
                }
                Step::Type(Type::Tuple(Tuple::Concrete(members))) => {
                    // Reserve work before enqueueing a wide ring of children.
                    remaining = remaining.checked_sub(members.len())?;
                    // Body frame, Tuple frame, and scheduled members.
                    bodies.last_mut()?.local += 2 + members.len();
                    pending.push(Step::Finish(members.len(), None));
                    pending.extend(members.iter().rev().map(Step::Type));
                }
                Step::Type(Type::UntypedAlias(data))
                    if let TypeAliasData::Ref(r) = data.as_ref()
                        && r.args.is_none()
                        && r.module_key().exact() == module =>
                {
                    // Body frame and the edge's Alias lookup frame.
                    bodies.last_mut()?.local += 2;
                    pending.push(Step::FinishRef(r.index));
                    pending.push(Step::Alias(r.index));
                }
                Step::Type(ty) if is_fixed_tuple_leaf(ty) => {
                    bodies.last_mut()?.local += 1;
                    costs.push(TupleAliasCost::LEAF);
                }
                Step::Type(_) => return None,
                Step::FinishRef(index) => {
                    let child = costs.pop()?;
                    bodies.last_mut()?.children.insert(index, child);
                    let mut cost = TupleAliasCost::LEAF;
                    cost.add_child(child);
                    costs.push(cost);
                }
                Step::Finish(n, alias) => {
                    let mut cost = TupleAliasCost::LEAF;
                    for child in costs.drain(costs.len() - n..) {
                        cost.add_child(child);
                    }
                    if let Some(index) = alias {
                        let RawBodyCost { local, children } = bodies.pop()?;
                        let mut upper = local;
                        let mut lower = local;
                        for child in children.values() {
                            // The edge already includes the child's first lookup.
                            upper = (upper + child.cold_output_upper_bound - 1)
                                .min(MAX_COMPACT_OUTPUT_STEPS + 1);
                            lower = lower
                                .max(local + child.cold_output_lower_bound - 1)
                                .min(MAX_COMPACT_OUTPUT_STEPS + 1);
                        }
                        cost.cold_output_upper_bound = upper;
                        cost.cold_output_lower_bound = lower;
                        visiting.shift_remove(&index);
                        // All transitively inspected rows were published in this Answers table.
                        // A partial or cyclic traversal never writes a row for that subgraph.
                        self.current().record_tuple_alias_cost(index, cost);
                    }
                    costs.push(cost);
                }
            }
        }
        costs.pop()
    }

    /// An alias may spill only if even a cold consumer can walk its whole graph.
    pub(crate) fn should_compact_tuple_alias(&self, root: TypeAliasIndex) -> bool {
        let Some(mut cost) = self.tuple_alias_cost(root) else {
            return false;
        };
        if !cost.exceeds_eager_budget() || cost.cold_output_lower_bound > MAX_COMPACT_OUTPUT_STEPS {
            return false;
        }
        if cost.cold_output_upper_bound <= MAX_COMPACT_OUTPUT_STEPS {
            return true;
        }
        // Distinct direct dependencies can share descendants. When the bounds
        // disagree, certify the exact cold work using the consumer's own walk.
        let raw = self.get(&KeyTypeAlias(root));
        let alias = TypeAliasRef {
            name: (*raw.name).clone(),
            args: None,
            compact_tuple: true,
            module_name: self.module().name(),
            module_path: self.module().path().clone(),
            index: root,
        };
        if let Some((_, exact)) = CompactTupleIndex::default().emit_with_cost(self, &alias, |_| 0) {
            cost.cold_output_lower_bound = exact;
            cost.cold_output_upper_bound = exact;
        } else {
            cost.cold_output_lower_bound = MAX_COMPACT_OUTPUT_STEPS + 1;
        }
        self.current().record_tuple_alias_cost(root, cost);
        cost.cold_output_upper_bound <= MAX_COMPACT_OUTPUT_STEPS
    }
}

#[cfg(test)]
mod export_tests {
    use std::path::PathBuf;

    use pyrefly_python::module_name::ModuleName;
    use pyrefly_python::module_path::ModulePath;
    use pyrefly_types::def_path::DefPath;
    use ruff_python_ast::name::Name;

    use super::*;

    fn reference(name: &'static str) -> TypeAliasRef {
        TypeAliasRef {
            name: Name::new_static(name),
            args: None,
            compact_tuple: true,
            module_name: ModuleName::from_str("aliases"),
            module_path: ModulePath::memory(PathBuf::from("aliases.py")),
            index: TypeAliasIndex::new(DefPath::top_level().child(name, 0)),
        }
    }

    #[test]
    fn failed_compact_tuple_walk_rolls_back_memo() {
        let cached = reference("Cached");
        let root = reference("Root");
        let child = reference("Child");
        let leaf = Type::None;
        let body = Type::Tuple(Tuple::Concrete(vec![
            Type::UntypedAlias(Box::new(TypeAliasData::Ref(child.clone()))),
            Type::None,
        ]));
        let lookup = |alias: &TypeAliasRef| {
            if alias.index == root.index {
                Some(&body)
            } else {
                Some(&leaf)
            }
        };
        let mut index = CompactTupleIndex::default();
        assert!(index.emit_bounded(&cached, lookup, |_| 7, 8).is_some());

        // The first child completes, but there is not enough work to finish Root.
        // Without rollback a second attempt could reuse Child and succeed.
        for _ in 0..2 {
            let mut emitted = 0;
            let result = index.emit_bounded(
                &root,
                lookup,
                |_| {
                    emitted += 1;
                    10 + emitted
                },
                9,
            );
            assert_eq!(result, None);
            assert!(
                emitted > 0,
                "failure must occur after the child was rendered"
            );
            assert_eq!(index.0.len(), 1);
            assert_eq!(index.0.get(&compact_alias_key(&cached)), Some(&7));
        }
        assert!(index.emit_bounded(&root, lookup, |_| 42, 16).is_some());
        assert_eq!(index.0.get(&compact_alias_key(&child)), Some(&42));
        assert_eq!(index.0.get(&compact_alias_key(&root)), Some(&42));
    }
}
