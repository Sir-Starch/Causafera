//! Finding every coarse cell's block and constitutive key, a chunk at a time, and
//! numbering the keys across chunks.

use std::collections::BTreeMap;

use causafera_geography::{
    HydrologyBoundaryMap, HydrologyCellKey, HydrologyField, HydrologyFieldSet, HydrologyGridMetric,
    SURFACE_CELL_COUNT,
};
use causafera_types::ChartChunkCoord;

use super::{HydrologyBlockKey, HydrologyConstitutiveKey, HydrologyError, HydrologyWorkers};

/// One coarse chunk's cells, each with its block and its key's number, in cell
/// order.
pub(super) struct ChunkKeys {
    /// The chunk's distinct keys, ascending.
    pub(super) keys: Vec<HydrologyConstitutiveKey>,
    /// Numbers name places in `keys` until [`number_keys`] replaces them.
    pub(super) cells: Vec<(HydrologyBlockKey, u32, HydrologyCellKey)>,
}

impl ChunkKeys {
    pub(super) fn of(
        chunk: ChartChunkCoord,
        field: &HydrologyField,
        level: u8,
        metric: HydrologyGridMetric,
        state: &HydrologyFieldSet,
        boundaries: &HydrologyBoundaryMap,
    ) -> Result<Self, HydrologyError> {
        let mut seen = BTreeMap::<HydrologyConstitutiveKey, u32>::new();
        let mut cells = Vec::with_capacity(SURFACE_CELL_COUNT);
        for (ordinal, ground) in field.substrate().iter().enumerate() {
            let cell = HydrologyCellKey::new(chunk, ordinal as u16)?;
            let block = HydrologyBlockKey::of(cell, level)?;
            let constitutive =
                HydrologyConstitutiveKey::of(cell, metric, ground, state, boundaries)?;
            let next = seen.len() as u32;
            let key = *seen.entry(constitutive).or_insert(next);
            cells.push((block, key, cell));
        }
        let mut ranks = vec![0_u32; seen.len()];
        let mut keys = Vec::with_capacity(seen.len());
        for (rank, (constitutive, first_seen)) in seen.into_iter().enumerate() {
            ranks[first_seen as usize] = rank as u32;
            keys.push(constitutive);
        }
        for entry in &mut cells {
            entry.1 = ranks[entry.1 as usize];
        }
        Ok(Self { keys, cells })
    }
}

/// Renumbers every cell's key to its place among all distinct keys, so that
/// ordering groups by number is ordering them by key, and returns those keys.
///
/// Heterogeneous ground has nearly as many keys as cells, so what is sorted is
/// where each key is, not the key.
pub(super) fn number_keys(
    chunks: &mut [ChunkKeys],
    workers: &HydrologyWorkers,
) -> Vec<HydrologyConstitutiveKey> {
    let mut places = chunks
        .iter()
        .enumerate()
        .flat_map(|(at, chunk)| (0..chunk.keys.len()).map(move |local| (at as u32, local as u32)))
        .collect::<Vec<_>>();
    let key_at = |&(at, local): &(u32, u32)| &chunks[at as usize].keys[local as usize];
    // Equal keys are interchangeable: each only receives the same number.
    workers.sort_unstable_by(&mut places, |a, b| key_at(a).cmp(key_at(b)));
    let mut keys = Vec::<HydrologyConstitutiveKey>::with_capacity(places.len());
    let mut numbers = chunks
        .iter()
        .map(|chunk| vec![0_u32; chunk.keys.len()])
        .collect::<Vec<_>>();
    for place in &places {
        let key = key_at(place);
        if keys.last() != Some(key) {
            keys.push(*key);
        }
        numbers[place.0 as usize][place.1 as usize] = keys.len() as u32 - 1;
    }
    keys.shrink_to_fit();
    for (chunk, numbers) in chunks.iter_mut().zip(numbers) {
        chunk.keys = Vec::new();
        for entry in &mut chunk.cells {
            entry.1 = numbers[entry.1 as usize];
        }
    }
    keys
}
