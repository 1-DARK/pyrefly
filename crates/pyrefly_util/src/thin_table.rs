/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! A table of rows and a tail of items in one allocation behind a single pointer.

use std::alloc::Layout;
use std::alloc::alloc;
use std::alloc::dealloc;
use std::alloc::handle_alloc_error;
use std::fmt;
use std::fmt::Debug;
use std::marker::PhantomData;
use std::mem;
use std::ptr::NonNull;
use std::slice;

/// The numbers of rows and tail items, at the start of a table's allocation.
#[derive(Clone, Copy)]
struct Header {
    rows: u32,
    tail: u32,
}

/// Where the keys, the values and the tail items of a table with some numbers of rows and tail
/// items lie in its allocation, after the header.
struct Parts {
    layout: Layout,
    keys: usize,
    values: usize,
    tail: usize,
}

impl Parts {
    #[inline]
    fn new<K, V, T>(rows: usize, tail: usize) -> Self {
        let too_large = "a `ThinTable` this large does not fit in memory";
        let array = |layout: Result<Layout, _>| layout.expect(too_large);
        let (layout, keys) = Layout::new::<Header>()
            .extend(array(Layout::array::<K>(rows)))
            .expect(too_large);
        let (layout, values) = layout
            .extend(array(Layout::array::<V>(rows)))
            .expect(too_large);
        let (layout, tail) = layout
            .extend(array(Layout::array::<T>(tail)))
            .expect(too_large);
        Self {
            layout,
            keys,
            values,
            tail,
        }
    }
}

/// Rows, each a key and a value, followed by a tail of items, in one allocation that starts with
/// their numbers. The table takes the space of one pointer, and so does an `Option` of it, which
/// makes it a compact representation for many small tables. Its contents are fixed once it is
/// built, except that the values can be changed in place.
///
/// The items are `Copy`, so freeing the allocation drops nothing.
pub struct ThinTable<K: Copy, V: Copy, T: Copy> {
    /// The allocation, laid out as `Parts::new::<K, V, T>` says for the numbers in its header, with
    /// every key, value and tail item written.
    ptr: NonNull<Header>,
    marker: PhantomData<(Box<[K]>, Box<[V]>, Box<[T]>)>,
}

// SAFETY: A table owns its allocation, which nothing else points to, and gives out references to
// its items only through references to itself, as a `Box<[K]>` would. So it can move to another
// thread when its items can.
unsafe impl<K: Copy + Send, V: Copy + Send, T: Copy + Send> Send for ThinTable<K, V, T> {}

// SAFETY: Sharing a table only shares references to its items, through `&self`, so it can be
// shared between threads when its items can.
unsafe impl<K: Copy + Sync, V: Copy + Sync, T: Copy + Sync> Sync for ThinTable<K, V, T> {}

impl<K: Copy, V: Copy, T: Copy> ThinTable<K, V, T> {
    /// A table of `rows` rows and `tail` tail items, which `fill` pushes, in any order.
    ///
    /// Panics if `fill` panics or pushes another number of rows or tail items, or if either number
    /// does not fit in a `u32`.
    pub fn build(
        rows: usize,
        tail: usize,
        fill: impl FnOnce(&mut ThinTableWriter<'_, K, V, T>),
    ) -> Self {
        let header = Header {
            rows: u32::try_from(rows).expect("a `ThinTable` has fewer than 2^32 rows"),
            tail: u32::try_from(tail).expect("a `ThinTable` has fewer than 2^32 tail items"),
        };
        let parts = Parts::new::<K, V, T>(rows, tail);
        // SAFETY: The layout extends the layout of the header, so its size is not zero.
        let Some(ptr) = NonNull::new(unsafe { alloc(parts.layout) }) else {
            handle_alloc_error(parts.layout)
        };
        // Frees the allocation if `fill` panics or pushes the wrong number of items, before any
        // table owns it.
        let guard = FreeOnDrop {
            ptr,
            layout: parts.layout,
        };
        // SAFETY: The layout extends the layout of the header, so the allocation starts with room
        // for a header, aligned for it.
        unsafe { ptr.cast::<Header>().write(header) };
        let mut writer = ThinTableWriter {
            base: ptr,
            parts: &parts,
            rows,
            tail,
            rows_written: 0,
            tail_written: 0,
            marker: PhantomData,
        };
        fill(&mut writer);
        // A writer only comes from `build`, and its lifetime keeps `fill` from swapping in the
        // writer of another table, but the table must not be made with unwritten items either way.
        assert!(
            writer.base == ptr,
            "a `ThinTable` was built with the writer of another table"
        );
        assert_eq!(
            writer.rows_written, rows,
            "a `ThinTable` was built with another number of rows"
        );
        assert_eq!(
            writer.tail_written, tail,
            "a `ThinTable` was built with another number of tail items"
        );
        mem::forget(guard);
        Self {
            ptr: ptr.cast(),
            marker: PhantomData,
        }
    }

    #[inline]
    fn header_and_parts(&self) -> (Header, Parts) {
        // SAFETY: The allocation starts with the header that `build` wrote, aligned for it.
        let header = unsafe { self.ptr.read() };
        let parts = Parts::new::<K, V, T>(header.rows as usize, header.tail as usize);
        (header, parts)
    }

    /// A pointer to the item at `offset` bytes into the allocation.
    ///
    /// # Safety
    ///
    /// `offset` must be one of the offsets that `header_and_parts` returns.
    #[inline]
    unsafe fn at<U>(&self, offset: usize) -> *mut U {
        // SAFETY: The caller passes the offset of a part of the allocation, which is in bounds.
        unsafe { self.ptr.cast::<u8>().add(offset).cast::<U>().as_ptr() }
    }

    /// The keys, the values and the tail items.
    #[inline]
    pub fn parts(&self) -> (&[K], &[V], &[T]) {
        let (header, parts) = self.header_and_parts();
        let (rows, tail) = (header.rows as usize, header.tail as usize);
        // SAFETY: `build` wrote `rows` keys at `parts.keys`, `rows` values at `parts.values` and
        // `tail` items at `parts.tail`, which `Parts::new` aligns for their types. They live as long
        // as `self`, and `&self` keeps them from being changed meanwhile.
        unsafe {
            (
                slice::from_raw_parts(self.at(parts.keys), rows),
                slice::from_raw_parts(self.at(parts.values), rows),
                slice::from_raw_parts(self.at(parts.tail), tail),
            )
        }
    }

    /// The keys, the values, which can be changed, and the tail items.
    #[inline]
    pub fn parts_mut(&mut self) -> (&[K], &mut [V], &[T]) {
        let (header, parts) = self.header_and_parts();
        let (rows, tail) = (header.rows as usize, header.tail as usize);
        // SAFETY: As for `parts`. The three parts do not overlap, and `&mut self` keeps any other
        // reference to them from existing meanwhile.
        unsafe {
            (
                slice::from_raw_parts(self.at(parts.keys), rows),
                slice::from_raw_parts_mut(self.at(parts.values), rows),
                slice::from_raw_parts(self.at(parts.tail), tail),
            )
        }
    }
}

impl<K: Copy, V: Copy, T: Copy> Drop for ThinTable<K, V, T> {
    fn drop(&mut self) {
        let (_, parts) = self.header_and_parts();
        // SAFETY: `build` allocated `self.ptr` with the layout that `Parts::new` computes for the
        // numbers in the header, and nothing uses the allocation once the table is dropped.
        unsafe { dealloc(self.ptr.cast::<u8>().as_ptr(), parts.layout) };
    }
}

impl<K: Copy, V: Copy, T: Copy> Clone for ThinTable<K, V, T> {
    fn clone(&self) -> Self {
        let (keys, values, tail) = self.parts();
        Self::build(keys.len(), tail.len(), |table| {
            for (&key, &value) in keys.iter().zip(values) {
                table.push_row(key, value);
            }
            for &item in tail {
                table.push_tail(item);
            }
        })
    }
}

impl<K: Copy + PartialEq, V: Copy + PartialEq, T: Copy + PartialEq> PartialEq
    for ThinTable<K, V, T>
{
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl<K: Copy + Eq, V: Copy + Eq, T: Copy + Eq> Eq for ThinTable<K, V, T> {}

impl<K: Copy + Debug, V: Copy + Debug, T: Copy + Debug> Debug for ThinTable<K, V, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (keys, values, tail) = self.parts();
        f.debug_struct("ThinTable")
            .field("keys", &keys)
            .field("values", &values)
            .field("tail", &tail)
            .finish()
    }
}

/// Pushes the rows and the tail items of a table that `ThinTable::build` is building.
pub struct ThinTableWriter<'a, K, V, T> {
    /// The allocation of the table, with room for `rows` rows and `tail` tail items where `parts`
    /// says.
    base: NonNull<u8>,
    parts: &'a Parts,
    rows: usize,
    tail: usize,
    rows_written: usize,
    tail_written: usize,
    marker: PhantomData<fn(K, V, T)>,
}

impl<K: Copy, V: Copy, T: Copy> ThinTableWriter<'_, K, V, T> {
    /// Pushes the next row. Panics if every row is pushed.
    pub fn push_row(&mut self, key: K, value: V) {
        assert!(
            self.rows_written < self.rows,
            "pushed more rows than the `ThinTable` has"
        );
        // SAFETY: Row `rows_written` is below `rows`, so its key and value lie in the arrays that
        // `parts` places in the allocation for `rows` rows, which `Parts::new` aligns for `K` and
        // `V`. Nothing else refers to the allocation while the table is built.
        unsafe {
            self.base
                .add(self.parts.keys)
                .cast::<K>()
                .add(self.rows_written)
                .write(key);
            self.base
                .add(self.parts.values)
                .cast::<V>()
                .add(self.rows_written)
                .write(value);
        }
        self.rows_written += 1;
    }

    /// Pushes the next tail item. Panics if every tail item is pushed.
    pub fn push_tail(&mut self, item: T) {
        assert!(
            self.tail_written < self.tail,
            "pushed more tail items than the `ThinTable` has"
        );
        // SAFETY: As for `push_row`, with item `tail_written` of `tail` at `parts.tail`.
        unsafe {
            self.base
                .add(self.parts.tail)
                .cast::<T>()
                .add(self.tail_written)
                .write(item);
        }
        self.tail_written += 1;
    }
}

/// Frees an allocation that no table owns yet.
struct FreeOnDrop {
    ptr: NonNull<u8>,
    layout: Layout,
}

impl Drop for FreeOnDrop {
    fn drop(&mut self) {
        // SAFETY: `build` allocated `ptr` with `layout`, and drops the guard only before any table
        // owns the allocation.
        unsafe { dealloc(self.ptr.as_ptr(), self.layout) };
    }
}

#[cfg(test)]
mod tests {
    use std::mem::size_of;

    use super::*;

    fn table(rows: &[(u64, u8)], tail: &[u16]) -> ThinTable<u64, u8, u16> {
        ThinTable::build(rows.len(), tail.len(), |table| {
            for &item in tail {
                table.push_tail(item);
            }
            for &(key, value) in rows {
                table.push_row(key, value);
            }
        })
    }

    #[test]
    fn test_parts_are_kept_apart() {
        let mut x = table(&[(1, 10), (2, 20), (3, 30)], &[7, 8]);
        assert_eq!(x.parts(), (&[1, 2, 3][..], &[10, 20, 30][..], &[7, 8][..]));
        x.parts_mut().1[1] = 21;
        assert_eq!(x.parts(), (&[1, 2, 3][..], &[10, 21, 30][..], &[7, 8][..]));
        let y = x.clone();
        assert_eq!(x, y);
        assert_ne!(x, table(&[(1, 10), (2, 21), (3, 30)], &[7]));
        assert_eq!(
            format!("{y:?}"),
            "ThinTable { keys: [1, 2, 3], values: [10, 21, 30], tail: [7, 8] }"
        );
    }

    #[test]
    fn test_empty_parts() {
        assert_eq!(table(&[], &[]).parts(), (&[][..], &[][..], &[][..]));
        assert_eq!(table(&[(1, 2)], &[]).parts(), (&[1][..], &[2][..], &[][..]));
        assert_eq!(table(&[], &[3]).parts(), (&[][..], &[][..], &[3][..]));
    }

    #[test]
    fn test_a_table_is_one_pointer() {
        assert_eq!(size_of::<ThinTable<u64, u32, u32>>(), size_of::<usize>());
        assert_eq!(
            size_of::<Option<ThinTable<u64, u32, u32>>>(),
            size_of::<usize>()
        );
    }

    #[test]
    #[should_panic(expected = "built with another number of rows")]
    fn test_too_few_rows_panic() {
        ThinTable::<u64, u8, u16>::build(2, 0, |table| table.push_row(1, 2));
    }

    #[test]
    #[should_panic(expected = "pushed more tail items")]
    fn test_too_many_tail_items_panic() {
        ThinTable::<u64, u8, u16>::build(0, 1, |table| {
            table.push_tail(1);
            table.push_tail(2);
        });
    }
}
