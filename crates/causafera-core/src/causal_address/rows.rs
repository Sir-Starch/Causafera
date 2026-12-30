//! Where a handle table keeps its entries: sixteen bytes each, in bounded
//! blocks.
//!
//! The events of one tick differ almost only in subject and ordinal. What they
//! share is written once, as a shape, and a row holds the number of its shape.
//! A block holds at most [`BLOCK_ROWS`] rows, so the table never reserves more
//! than that beyond what it holds, and a collection gives the old blocks back one
//! by one as it fills the new ones.

use std::collections::HashMap;

use causafera_types::TraceId;

use super::{CausalAddressError, EventAddressV1};

/// Rows of one block. A power of two, so that a growing block ends exactly here.
const BLOCK_ROWS: usize = 1 << 16;
/// The bit of a row's shape number that says a later event cited the row's.
const CITED: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HandleEntry {
    pub(super) address: EventAddressV1,
    /// Zero for an event that descends from no anchor.
    pub(super) anchor_epoch: u64,
    /// Whether a later event cited this one, which bars it from becoming the
    /// anchor.
    pub(super) cited: bool,
}

/// What neighbouring events share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Shape {
    completed_tick: u64,
    anchor_epoch: u64,
    stable_producer_id: u32,
    operation_schema_id: u32,
    /// The upper half of the subject, which is its namespace.
    subject_high: u32,
    substage: u16,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    /// How far the handle lies past the first of its block.
    offset: u32,
    subject_low: u32,
    operation_ordinal: u32,
    /// The number of the shape, with [`CITED`] beside it.
    shape: u32,
}

#[derive(Clone, Debug)]
struct Block {
    first: u64,
    /// Strictly ascending by offset, and never empty.
    rows: Vec<Row>,
}

/// Entries strictly ascending by handle.
#[derive(Clone, Debug, Default)]
pub(super) struct Rows {
    blocks: Vec<Block>,
    shapes: Vec<Shape>,
    numbers: HashMap<Shape, u32>,
    /// The shape last numbered, which the next event usually has too.
    last_number: u32,
    len: usize,
}

/// Two are equal when they hold the same entries, however they are cut.
impl PartialEq for Rows {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl Eq for Rows {}

impl Rows {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The first and last handle held.
    pub(super) fn span(&self) -> Option<(u64, u64)> {
        let first = self.blocks.first()?;
        let last = self.blocks.last()?;
        Some((
            first.first,
            last.first + u64::from(last.rows.last()?.offset),
        ))
    }

    pub(super) fn resident_bytes(&self) -> usize {
        let rows: usize = self.blocks.iter().map(|block| block.rows.capacity()).sum();
        rows * size_of::<Row>()
            + self.blocks.capacity() * size_of::<Block>()
            + self.shapes.capacity() * size_of::<Shape>()
            + self.numbers.capacity() * (size_of::<(Shape, u32)>() + 1)
    }

    /// Appends an entry. `handle` is past every one held.
    pub(super) fn push(
        &mut self,
        handle: TraceId,
        entry: HandleEntry,
    ) -> Result<(), CausalAddressError> {
        let shape = self.number(Self::shape_of(entry))?;
        self.append(
            handle.raw(),
            Row {
                offset: 0,
                subject_low: entry.address.stable_subject_id as u32,
                operation_ordinal: entry.address.operation_ordinal,
                shape: shape | if entry.cited { CITED } else { 0 },
            },
        );
        Ok(())
    }

    pub(super) fn get(&self, handle: TraceId) -> Option<HandleEntry> {
        let (block, row) = self.locate(handle.raw())?;
        Some(self.entry(self.blocks[block].rows[row]))
    }

    /// Changes what a held entry descends from and whether it is cited; its
    /// address stays.
    pub(super) fn set(
        &mut self,
        handle: TraceId,
        anchor_epoch: u64,
        cited: bool,
    ) -> Result<(), CausalAddressError> {
        let (block, row) = self
            .locate(handle.raw())
            .ok_or(CausalAddressError::UnknownHandle(handle.raw()))?;
        let held = self.blocks[block].rows[row].shape & !CITED;
        let mut shape = self.shapes[held as usize];
        let number = if shape.anchor_epoch == anchor_epoch {
            held
        } else {
            shape.anchor_epoch = anchor_epoch;
            self.number(shape)?
        };
        self.blocks[block].rows[row].shape = number | if cited { CITED } else { 0 };
        Ok(())
    }

    /// Drops `handle` and everything after it.
    pub(super) fn truncate_from(&mut self, handle: u64) {
        while let Some(block) = self.blocks.last_mut() {
            let kept = block
                .rows
                .partition_point(|row| block.first + u64::from(row.offset) < handle);
            self.len -= block.rows.len() - kept;
            if kept > 0 {
                block.rows.truncate(kept);
                break;
            }
            self.blocks.pop();
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (TraceId, HandleEntry)> + '_ {
        self.blocks.iter().flat_map(move |block| {
            block.rows.iter().map(move |&row| {
                (
                    TraceId::new(block.first + u64::from(row.offset)),
                    self.entry(row),
                )
            })
        })
    }

    pub(super) fn handles(&self) -> impl Iterator<Item = u64> + '_ {
        self.blocks.iter().flat_map(|block| {
            block
                .rows
                .iter()
                .map(move |row| block.first + u64::from(row.offset))
        })
    }

    /// Keeps the entries `keep` answers yes for, and the shapes they use.
    pub(super) fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        let blocks = std::mem::take(&mut self.blocks);
        let shapes = std::mem::take(&mut self.shapes);
        self.numbers = HashMap::new();
        self.len = 0;
        // The new number of each old shape, once one of its rows is kept.
        let mut renumbered = vec![None::<u32>; shapes.len()];
        for block in blocks {
            for &row in &block.rows {
                let handle = block.first + u64::from(row.offset);
                if !keep(handle) {
                    continue;
                }
                let old = (row.shape & !CITED) as usize;
                let number = *renumbered[old].get_or_insert_with(|| {
                    // Fewer shapes than before, so the number fits.
                    let number = self.shapes.len() as u32;
                    self.shapes.push(shapes[old]);
                    self.numbers.insert(shapes[old], number);
                    number
                });
                self.append(
                    handle,
                    Row {
                        shape: number | (row.shape & CITED),
                        ..row
                    },
                );
            }
        }
        self.last_number = 0;
    }

    /// Visits each of `ascending`, which must strictly increase, in one pass.
    /// A handle that is not held, or is out of order, is reported as unknown.
    pub(super) fn resolve_ascending(
        &self,
        ascending: &[TraceId],
        mut visit: impl FnMut(TraceId, HandleEntry),
    ) -> Result<(), CausalAddressError> {
        let (mut at_block, mut at_row) = (0, 0);
        for &handle in ascending {
            let unknown = CausalAddressError::UnknownHandle(handle.raw());
            while self
                .blocks
                .get(at_block + 1)
                .is_some_and(|next| next.first <= handle.raw())
            {
                at_block += 1;
                at_row = 0;
            }
            let block = self.blocks.get(at_block).ok_or(unknown)?;
            let offset = handle
                .raw()
                .checked_sub(block.first)
                .and_then(|offset| u32::try_from(offset).ok())
                .ok_or(unknown)?;
            let rest = &block.rows[at_row..];
            // Gallop: the next handle is usually a few rows on.
            let mut bound = 1;
            while bound < rest.len() && rest[bound].offset < offset {
                bound *= 2;
            }
            let position = rest[..rest.len().min(bound + 1)]
                .binary_search_by_key(&offset, |row| row.offset)
                .map_err(|_| unknown)?;
            visit(handle, self.entry(rest[position]));
            at_row += position + 1;
        }
        Ok(())
    }

    fn locate(&self, handle: u64) -> Option<(usize, usize)> {
        let block = self
            .blocks
            .partition_point(|block| block.first <= handle)
            .checked_sub(1)?;
        let offset = u32::try_from(handle - self.blocks[block].first).ok()?;
        let row = self.blocks[block]
            .rows
            .binary_search_by_key(&offset, |row| row.offset)
            .ok()?;
        Some((block, row))
    }

    fn entry(&self, row: Row) -> HandleEntry {
        let shape = self.shapes[(row.shape & !CITED) as usize];
        HandleEntry {
            address: EventAddressV1 {
                completed_tick: shape.completed_tick,
                stable_producer_id: shape.stable_producer_id,
                operation_schema_id: shape.operation_schema_id,
                stable_subject_id: (u64::from(shape.subject_high) << 32)
                    | u64::from(row.subject_low),
                operation_ordinal: row.operation_ordinal,
                substage: shape.substage,
            },
            anchor_epoch: shape.anchor_epoch,
            cited: row.shape & CITED != 0,
        }
    }

    fn shape_of(entry: HandleEntry) -> Shape {
        Shape {
            completed_tick: entry.address.completed_tick,
            anchor_epoch: entry.anchor_epoch,
            stable_producer_id: entry.address.stable_producer_id,
            operation_schema_id: entry.address.operation_schema_id,
            subject_high: (entry.address.stable_subject_id >> 32) as u32,
            substage: entry.address.substage,
        }
    }

    fn number(&mut self, shape: Shape) -> Result<u32, CausalAddressError> {
        if self.shapes.get(self.last_number as usize) == Some(&shape) {
            return Ok(self.last_number);
        }
        let number = match self.numbers.get(&shape) {
            Some(&number) => number,
            None => {
                let number = u32::try_from(self.shapes.len())
                    .ok()
                    .filter(|&number| number < CITED)
                    .ok_or(CausalAddressError::HandlesExhausted)?;
                self.shapes.push(shape);
                self.numbers.insert(shape, number);
                number
            }
        };
        self.last_number = number;
        Ok(number)
    }

    /// Puts `row` at `handle`, opening a block if the last one is full or cannot
    /// reach that far.
    fn append(&mut self, handle: u64, row: Row) {
        let offset = self.blocks.last().and_then(|block| {
            (block.rows.len() < BLOCK_ROWS)
                .then(|| u32::try_from(handle - block.first).ok())
                .flatten()
        });
        match (offset, self.blocks.last_mut()) {
            (Some(offset), Some(block)) => block.rows.push(Row { offset, ..row }),
            _ => self.blocks.push(Block {
                first: handle,
                rows: vec![Row { offset: 0, ..row }],
            }),
        }
        self.len += 1;
    }
}
