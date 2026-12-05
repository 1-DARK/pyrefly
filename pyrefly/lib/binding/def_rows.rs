/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::hash::Hash;

use fxhash::FxHashMap;

/// The rows of one kind of definition of a module, found by id. Each row is boxed, so that the
/// empty slots of the map stay small, and keeps the definition's position among the definitions of
/// its kind in source order.
#[derive(Debug, Clone)]
pub(crate) struct DefRows<K, V> {
    rows: FxHashMap<K, Row<V>>,
}

#[derive(Debug, Clone)]
struct Row<V> {
    position: u32,
    row: Box<V>,
}

impl<K: Copy + Eq + Hash, V> DefRows<K, V> {
    pub(crate) fn new() -> Self {
        Self {
            rows: FxHashMap::default(),
        }
    }

    /// Add `row` under `id`, which no row has, after the rows added so far.
    pub(crate) fn push(&mut self, id: K, row: V) {
        let position = self.rows.len() as u32;
        let previous = self.rows.insert(
            id,
            Row {
                position,
                row: Box::new(row),
            },
        );
        debug_assert!(previous.is_none());
    }

    /// The position of the row of `id` among the rows in the order they were added, which is
    /// source order.
    pub(crate) fn position(&self, id: K) -> Option<usize> {
        Some(self.rows.get(&id)?.position as usize)
    }

    pub(crate) fn get(&self, id: K) -> Option<&V> {
        Some(&self.rows.get(&id)?.row)
    }

    pub(crate) fn get_mut(&mut self, id: K) -> Option<&mut V> {
        Some(&mut self.rows.get_mut(&id)?.row)
    }

    /// The ids and rows, in no particular order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.rows.iter().map(|(id, row)| (id, &*row.row))
    }

    /// Release the spare capacity of the map, which no row is added to after the binding.
    pub(crate) fn shrink_to_fit(&mut self) {
        self.rows.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use pyrefly_types::class::ClassDefId;
    use pyrefly_types::def_path::DefPath;

    use super::*;

    fn id(name: &str, index: u32) -> ClassDefId {
        ClassDefId::new(DefPath::top_level().child(name, index))
    }

    /// Every row is found under its id, with its position, including after the table grows.
    #[test]
    fn test_rows_are_found_by_id() {
        let mut rows = DefRows::new();
        let ids = (0..100).map(|i| id("C", i)).collect::<Vec<_>>();
        for (i, id) in ids.iter().enumerate() {
            rows.push(*id, i);
        }
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(rows.position(*id), Some(i));
            assert_eq!(rows.get(*id), Some(&i));
        }
        assert_eq!(rows.position(id("D", 0)), None);
        *rows.get_mut(ids[3]).unwrap() = 1000;
        assert_eq!(rows.get(ids[3]), Some(&1000));
        let mut iterated = rows.iter().map(|(id, row)| (*id, *row)).collect::<Vec<_>>();
        iterated.sort();
        let mut expected = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, if i == 3 { 1000 } else { i }))
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(iterated, expected);
    }

    #[test]
    fn test_empty_rows_find_nothing() {
        let rows = DefRows::<ClassDefId, ()>::new();
        assert_eq!(rows.position(id("C", 0)), None);
    }
}
