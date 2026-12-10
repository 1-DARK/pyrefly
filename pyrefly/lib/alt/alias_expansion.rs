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
use pyrefly_types::types::Type;
use starlark_map::small_set::SmallSet;

const MAX_COMPACT_OUTPUT_STEPS: usize = 65_536;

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
