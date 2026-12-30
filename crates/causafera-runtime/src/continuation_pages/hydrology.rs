//! Hydrology's continuation pages.
//!
//! What never changes, what changes and where it came from are separate pages,
//! and the per-cell ones are split by chunk, so a tick rewrites only the pages
//! it changed. Pages are written straight from the live state.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use causafera_core::{CausalHandleTable, EventAddressV1};
use causafera_domains::HydrologyWorkers;
use causafera_geography::{
    HydrologyCellState, HydrologyCellStorage, HydrologyConveyanceEdge, HydrologyConveyanceGraph,
    HydrologyEdgeKey, HydrologyField, HydrologyFieldSet, MAX_HYDROLOGY_EDGES, SURFACE_CELL_COUNT,
};
use causafera_persistence::{
    LittleEndianDecoder, LittleEndianEncoder, MAX_PAGE_PAYLOAD, Page, PageKey, PersistenceError,
    page_digest_uncounted,
};
use causafera_types::{ChartChunkCoord, ChunkCoord, SpatialChartId, TraceId, WaterVolume};

use super::{Keeping, PageSink, Sliced, Stored, dictionary, payload, push_slices};
use crate::snapshot_sections::*;
use crate::{HydrologyRuntimeState, RuntimeError};

/// The schema version of every hydrology page.
pub(super) const LAYOUT_VERSION: u16 = 0x0101;

/// Policy, sequences, metrics, resolution, active region and forcing.
const HEAD: u16 = 1;
const BOUNDARIES: u16 = 2;
const REGISTRY: u16 = 3;
/// One chunk's water and settlement fingerprints.
const CELL_VALUES: u16 = 4;
/// The events that last changed one chunk's cells.
const CELL_ORIGINS: u16 = 5;
/// One chunk's ground, which no tick changes.
const SUBSTRATE: u16 = 6;
/// The conveyance edges whose low cell is in one chunk.
const EDGE_VALUES: u16 = 7;
const EDGE_ORIGINS: u16 = 8;

/// The value V10 keeps where V9 numbers its aggregation nodes.
const NO_NODES: u64 = 1;

/// Items whose pages may be held at one time.
const MOST_AT_ONCE: usize = 16;

type Reference<'a> = dyn FnMut(TraceId) -> u64 + 'a;

fn key(kind: u16) -> PageKey {
    PageKey {
        domain_schema: u32::from(HYDROLOGY_SECTION_ID),
        chart: 0,
        stable_partition: 0,
        page_kind: kind,
        page_ordinal: 0,
    }
}

/// A chunk's page: `x` and `y` name the partition, `z` the ordinal.
fn chunk_key(kind: u16, chunk: ChartChunkCoord) -> PageKey {
    PageKey {
        chart: chunk.chart.raw(),
        stable_partition: (u64::from(chunk.chunk.x as u32) << 32) | u64::from(chunk.chunk.y as u32),
        page_ordinal: chunk.chunk.z as u32,
        ..key(kind)
    }
}

fn chunk_of(key: PageKey) -> ChartChunkCoord {
    ChartChunkCoord::new(
        SpatialChartId::new(key.chart),
        ChunkCoord::new(
            (key.stable_partition >> 32) as u32 as i32,
            key.stable_partition as u32 as i32,
            key.page_ordinal as i32,
        ),
    )
}

struct Writer<'a, 's> {
    sink: &'a mut PageSink<'s>,
}

/// A body whose event references are written as indices of the dictionary
/// put before it.
fn referring(
    table: &CausalHandleTable,
    anchored: bool,
    write: impl Fn(&mut LittleEndianEncoder<'_>, &mut Reference<'_>),
) -> Result<Vec<u8>, RuntimeError> {
    let mut handles = Vec::new();
    let mut scratch = Vec::new();
    write(&mut LittleEndianEncoder::new(&mut scratch), &mut |trace| {
        handles.push(trace);
        0
    });
    let (entries, index) = dictionary(&handles, table, anchored)?;
    let mut body = Vec::with_capacity(scratch.len());
    write(&mut LittleEndianEncoder::new(&mut body), &mut |trace| {
        index[&trace]
    });
    Ok(payload(&entries, &body))
}

/// A page one thread made, with its digest and what hashing it cost.
type Made = (Page, [u8; 32], u64);

fn chunk_page(kind: u16, chunk: ChartChunkCoord, payload: Vec<u8>) -> Result<Made, RuntimeError> {
    if payload.len() > MAX_PAGE_PAYLOAD {
        return Err(RuntimeError::InvalidSnapshot("a chunk page is too large"));
    }
    let (digest, hashed) = page_digest_uncounted(LAYOUT_VERSION, &payload);
    let page = Page {
        key: chunk_key(kind, chunk),
        schema_version: LAYOUT_VERSION,
        payload,
    };
    Ok((page, digest, hashed))
}

impl Writer<'_, '_> {
    /// `write` runs twice: once to learn what it refers to, then to write the
    /// references as indices of that dictionary.
    fn whole(&mut self, kind: u16, payload: Vec<u8>) -> Result<(), RuntimeError> {
        push_slices(self.sink, key(kind), LAYOUT_VERSION, &payload)
    }

    /// The registry, which grows with every cell of the world and so is never
    /// held whole.
    fn registry(
        &mut self,
        registry: &Arc<crate::HydrologyObjectRegistry>,
        mut keeping: Option<&mut Keeping<'_>>,
    ) -> Result<(), RuntimeError> {
        if let Some(keeping) = keeping.as_deref_mut()
            && keeping.take_registry(registry)
        {
            return Ok(());
        }
        let mut made = Vec::new();
        let sink = &mut *self.sink;
        let mut noted = |page: Page, digest| {
            made.push((page.key, digest));
            sink(page, digest)
        };
        let mut out = Sliced::new(&mut noted, key(REGISTRY), LAYOUT_VERSION);
        // Nothing here refers to an event.
        out.dictionary(&[])?;
        hydrology_registry_pieces(registry, &mut |piece| out.write(piece))?;
        out.finish()?;
        if let Some(keeping) = keeping {
            keeping.keep_registry(registry, made);
        }
        Ok(())
    }

    /// The pages of each item, made by `workers` a few items at a time and
    /// handed on in item order, so that only those few are ever held.
    fn per_chunk<I: Sync>(
        &mut self,
        workers: &HydrologyWorkers,
        items: &[I],
        make: impl Fn(&I) -> Result<Vec<Made>, RuntimeError> + Sync,
        mut note: impl FnMut(&Page, [u8; 32]),
    ) -> Result<(), RuntimeError> {
        // However many threads there are, so that what is held stays bounded.
        for batch in items.chunks((workers.threads() * 2).min(MOST_AT_ONCE)) {
            for (page, digest, hashed) in workers
                .map(batch, |_, item| make(item))?
                .into_iter()
                .flatten()
            {
                causafera_core::cost_profile::hashed(hashed);
                note(&page, digest);
                (self.sink)(page, digest)?;
            }
        }
        Ok(())
    }
}

/// The content of a page that refers to no event, which one pass writes.
fn unreferenced(write: impl FnOnce(&mut LittleEndianEncoder<'_>)) -> Vec<u8> {
    let mut body = Vec::new();
    write(&mut LittleEndianEncoder::new(&mut body));
    payload(&[], &body)
}

/// Visits every handle [`encode`] writes, without encoding anything.
pub(super) fn visit_references(state: &HydrologyRuntimeState, visit: &mut dyn FnMut(TraceId)) {
    let HydrologyRuntimeState {
        enabled,
        fields,
        conveyance,
        resolution,
        forcing,
        // No event references.
        boundaries: _,
        metrics: _,
        active: _,
        resolution_policy: _,
        registry: _,
        // Evidence and its numbering, which V10 does not keep.
        next_node_id: _,
        receipts: _,
        conservation_receipts: _,
        retained_batches: _,
    } = state;
    visit(fields.conservation_last_change());
    if !enabled {
        return;
    }
    for entry in resolution.values() {
        visit(entry.last_change());
    }
    for record in forcing {
        visit(record.origin_trace());
    }
    for field in fields.fields().values() {
        for cell in field.cells() {
            visit(cell.surface_last_change());
            visit(cell.soil_last_change());
            visit(cell.groundwater_last_change());
            visit(cell.forcing_last_change());
        }
    }
    for edge in conveyance.edges().iter() {
        visit(edge.last_change());
    }
}

pub(super) fn encode(
    state: &HydrologyRuntimeState,
    table: &CausalHandleTable,
    anchored: bool,
    workers: &HydrologyWorkers,
    mut keeping: Option<&mut Keeping<'_>>,
    sink: &mut PageSink<'_>,
) -> Result<(), RuntimeError> {
    let HydrologyRuntimeState {
        enabled,
        fields,
        conveyance,
        boundaries,
        // Written by the head.
        metrics: _,
        active: _,
        resolution: _,
        resolution_policy: _,
        forcing,
        registry,
        // Evidence and its numbering, which V10 does not keep.
        next_node_id: _,
        receipts: _,
        conservation_receipts: _,
        retained_batches: _,
    } = state;
    let mut writer = Writer { sink };
    let head = referring(table, anchored, |enc, reference| {
        encode_bool(enc, *enabled);
        if !enabled {
            // A disabled state still holds the placeholder a continuation
            // resolves like any reference.
            enc.write_u64(reference(fields.conservation_last_change()));
        } else {
            encode_hydrology_head(enc, state, NO_NODES, reference);
            encode_hydrology_forcing(enc, forcing, reference);
        }
    })?;
    writer.whole(HEAD, head)?;
    if !enabled {
        return Ok(());
    }
    writer.whole(
        BOUNDARIES,
        unreferenced(|enc| encode_hydrology_boundaries(enc, boundaries)),
    )?;
    writer.registry(registry, keeping.as_deref_mut())?;

    // With each chunk, whether its ground has to be written.
    let chunks: Vec<(ChartChunkCoord, &HydrologyField, bool)> = fields
        .fields()
        .iter()
        .map(|(&chunk, field)| {
            let kept = keeping
                .as_deref_mut()
                .is_some_and(|keeping| keeping.take_ground(chunk, &field.shared_substrate()));
            (chunk, field, !kept)
        })
        .collect();
    let make = |&(chunk, field, write_ground): &(ChartChunkCoord, &HydrologyField, bool)| {
        let values = unreferenced(|enc| {
            for cell in field.cells() {
                write_storage(enc, cell.storage());
                enc.write_fixed(&cell.forcing_input_fingerprint().bytes());
                write_storage(enc, cell.last_change_before());
            }
        });
        let origins = referring(table, anchored, |enc, reference| {
            for cell in field.cells() {
                for origin in [
                    cell.surface_last_change(),
                    cell.soil_last_change(),
                    cell.groundwater_last_change(),
                    cell.forcing_last_change(),
                ] {
                    enc.write_u64(reference(origin));
                }
            }
        })?;
        let mut made = vec![
            chunk_page(CELL_VALUES, chunk, values)?,
            chunk_page(CELL_ORIGINS, chunk, origins)?,
        ];
        if write_ground {
            let substrate = unreferenced(|enc| {
                for ground in field.substrate() {
                    encode_hydrology_substrate(enc, ground);
                }
            });
            made.push(chunk_page(SUBSTRATE, chunk, substrate)?);
        }
        Ok(made)
    };
    writer.per_chunk(workers, &chunks, make, |page, digest| {
        if page.key.page_kind == SUBSTRATE
            && let Some(keeping) = keeping.as_deref_mut()
        {
            let chunk = chunk_of(page.key);
            if let Some(field) = fields.fields().get(&chunk) {
                keeping.keep_ground(chunk, field.shared_substrate(), (page.key, digest));
            }
        }
    })?;

    let mut edges = BTreeMap::<ChartChunkCoord, Vec<&HydrologyConveyanceEdge>>::new();
    for edge in conveyance.edges() {
        let key = edge.key();
        edges.entry(key.low().chunk()).or_default().push(edge);
    }
    let edges: Vec<_> = edges.into_iter().collect();
    writer.per_chunk(
        workers,
        &edges,
        |(chunk, edges)| {
            let values = unreferenced(|enc| {
                enc.write_u64(edges.len() as u64);
                for edge in edges {
                    encode_hydrology_cell(enc, edge.key().low());
                    encode_hydrology_cell(enc, edge.key().high());
                    encode_hydrology_cell(enc, edge.outlet());
                    enc.write_u64(edge.storage().get());
                    enc.write_u64(edge.capacity().get());
                    encode_hydraulic_fraction(enc, edge.release());
                    enc.write_u64(edge.inlet_capacity_per_tick().get());
                    enc.write_u64(edge.last_change_before().get());
                }
            });
            let origins = referring(table, anchored, |enc, reference| {
                for edge in edges {
                    enc.write_u64(reference(edge.last_change()));
                }
            })?;
            Ok(vec![
                chunk_page(EDGE_VALUES, *chunk, values)?,
                chunk_page(EDGE_ORIGINS, *chunk, origins)?,
            ])
        },
        |_, _| {},
    )?;
    Ok(())
}

fn write_storage(enc: &mut LittleEndianEncoder<'_>, storage: HydrologyCellStorage) {
    enc.write_u64(storage.surface.get());
    enc.write_u64(storage.soil.get());
    enc.write_u64(storage.groundwater.get());
}

fn read_storage(
    dec: &mut LittleEndianDecoder<'_>,
) -> Result<HydrologyCellStorage, PersistenceError> {
    Ok(HydrologyCellStorage::new(
        WaterVolume::new(dec.read_u64()?),
        WaterVolume::new(dec.read_u64()?),
        WaterVolume::new(dec.read_u64()?),
    ))
}

/// The hydrology pages of one set, with their dictionaries read.
#[derive(Default)]
pub(super) struct StoredPages {
    /// Kind, then the chunk for a per-chunk page.
    pages: BTreeMap<(u16, Option<ChartChunkCoord>), Stored>,
}

impl StoredPages {
    /// Takes the pages in key order and reads each one's dictionary into
    /// `entries`.
    pub(super) fn parse(
        pages: &[&Page],
        entries: &mut BTreeMap<EventAddressV1, bool>,
    ) -> Result<Self, RuntimeError> {
        let out_of_place = RuntimeError::InvalidSnapshot("a page is out of place");
        let mut payloads = BTreeMap::<(u16, Option<ChartChunkCoord>), Vec<u8>>::new();
        let mut ordinals = BTreeMap::<u16, u32>::new();
        for page in pages {
            let key = page.key;
            if page.schema_version != LAYOUT_VERSION {
                return Err(RuntimeError::InvalidSnapshot(
                    "unsupported page section version",
                ));
            }
            let chunk = match key.page_kind {
                HEAD | BOUNDARIES | REGISTRY => {
                    let ordinal = ordinals.entry(key.page_kind).or_default();
                    if key.chart != 0 || key.stable_partition != 0 || key.page_ordinal != *ordinal {
                        return Err(out_of_place);
                    }
                    *ordinal += 1;
                    None
                }
                CELL_VALUES | CELL_ORIGINS | SUBSTRATE | EDGE_VALUES | EDGE_ORIGINS => {
                    Some(chunk_of(key))
                }
                _ => return Err(out_of_place),
            };
            payloads
                .entry((key.page_kind, chunk))
                .or_default()
                .extend_from_slice(&page.payload);
        }
        let mut stored = Self::default();
        for (place, payload) in payloads {
            stored
                .pages
                .insert(place, Stored::parse(&payload, entries)?);
        }
        Ok(stored)
    }

    fn take(&mut self, kind: u16, chunk: Option<ChartChunkCoord>) -> Result<Stored, RuntimeError> {
        self.pages
            .remove(&(kind, chunk))
            .ok_or(RuntimeError::InvalidSnapshot("a hydrology page is missing"))
    }

    fn chunks(&self, kind: u16) -> BTreeSet<ChartChunkCoord> {
        self.pages
            .keys()
            .filter(|(held, _)| *held == kind)
            .filter_map(|(_, chunk)| *chunk)
            .collect()
    }

    /// The state the pages hold, its references replaced by `handles`.
    pub(super) fn decode(
        mut self,
        handles: &BTreeMap<EventAddressV1, TraceId>,
    ) -> Result<HydrologyRuntimeState, RuntimeError> {
        let head = self.take(HEAD, None)?;
        let mut state = HydrologyRuntimeState::disabled();
        let mut dec = LittleEndianDecoder::new(&head.body);
        if !decode_bool(&mut dec)? {
            let placeholder = resolver(&head, handles)(dec.read_u64()?)?;
            require_empty(&dec)?;
            state.fields.visit_traces(&mut |trace| *trace = placeholder);
            self.require_consumed()?;
            return Ok(state);
        }
        let mut reference = resolver(&head, handles);
        let decoded = decode_hydrology_head(&mut dec, &mut reference)?;
        state.forcing = decode_hydrology_forcing(&mut dec, &mut reference)?;
        require_empty(&dec)?;

        let boundaries = self.take(BOUNDARIES, None)?;
        let mut dec = LittleEndianDecoder::new(&boundaries.body);
        state.boundaries = decode_hydrology_boundaries(&mut dec)?;
        require_empty(&dec)?;
        let registry = self.take(REGISTRY, None)?;
        let mut dec = LittleEndianDecoder::new(&registry.body);
        state.registry = Arc::new(decode_hydrology_registry(&mut dec)?);
        require_empty(&dec)?;

        let mut fields = Vec::new();
        for chunk in self.chunks(CELL_VALUES) {
            let values = self.take(CELL_VALUES, Some(chunk))?;
            let origins = self.take(CELL_ORIGINS, Some(chunk))?;
            let substrate = self.take(SUBSTRATE, Some(chunk))?;
            let mut value = LittleEndianDecoder::new(&values.body);
            let mut origin = LittleEndianDecoder::new(&origins.body);
            let mut ground = LittleEndianDecoder::new(&substrate.body);
            let mut reference = resolver(&origins, handles);
            let mut cells = Vec::with_capacity(SURFACE_CELL_COUNT);
            let mut grounds = Vec::with_capacity(SURFACE_CELL_COUNT);
            for _ in 0..SURFACE_CELL_COUNT {
                let storage = read_storage(&mut value)?;
                let fingerprint = causafera_core::StateFingerprint::new(*value.read_fixed::<32>()?);
                let before = read_storage(&mut value)?;
                let surface = reference(origin.read_u64()?)?;
                let soil = reference(origin.read_u64()?)?;
                let groundwater = reference(origin.read_u64()?)?;
                let forcing = reference(origin.read_u64()?)?;
                cells.push(HydrologyCellState::from_parts(
                    storage,
                    surface,
                    soil,
                    groundwater,
                    fingerprint,
                    forcing,
                    before,
                ));
                grounds.push(decode_hydrology_substrate(&mut ground)?);
            }
            require_empty(&value)?;
            require_empty(&origin)?;
            require_empty(&ground)?;
            fields
                .push(HydrologyField::from_parts(chunk, cells, grounds).map_err(hydrology_codec)?);
        }

        let mut edges = Vec::new();
        for chunk in self.chunks(EDGE_VALUES) {
            let values = self.take(EDGE_VALUES, Some(chunk))?;
            let origins = self.take(EDGE_ORIGINS, Some(chunk))?;
            let mut value = LittleEndianDecoder::new(&values.body);
            let mut origin = LittleEndianDecoder::new(&origins.body);
            let mut reference = resolver(&origins, handles);
            let count = read_count(&mut value, MAX_HYDROLOGY_EDGES, "hydrology conveyance edge")?;
            for _ in 0..count {
                let low = decode_hydrology_cell(&mut value)?;
                let high = decode_hydrology_cell(&mut value)?;
                let outlet = decode_hydrology_cell(&mut value)?;
                let key = HydrologyEdgeKey::new(low, high).map_err(hydrology_codec)?;
                edges.push(
                    HydrologyConveyanceEdge::new(
                        key,
                        outlet,
                        WaterVolume::new(value.read_u64()?),
                        WaterVolume::new(value.read_u64()?),
                        decode_hydraulic_fraction(&mut value)?,
                        WaterVolume::new(value.read_u64()?),
                        reference(origin.read_u64()?)?,
                        WaterVolume::new(value.read_u64()?),
                    )
                    .map_err(hydrology_codec)?,
                );
            }
            require_empty(&value)?;
            require_empty(&origin)?;
        }
        self.require_consumed()?;

        state.enabled = true;
        state.fields = HydrologyFieldSet::from_parts(
            fields,
            &decoded.metrics,
            decoded.batch_sequence,
            decoded.conservation_last_change,
        )
        .map_err(hydrology_codec)?;
        state.conveyance = HydrologyConveyanceGraph::new(edges).map_err(hydrology_codec)?;
        state.metrics = decoded.metrics;
        state.active = decoded.active;
        state.resolution = decoded.resolution;
        state.resolution_policy = decoded.resolution_policy;
        state.next_node_id = decoded.next_node_id;
        Ok(state)
    }

    fn require_consumed(&self) -> Result<(), RuntimeError> {
        if self.pages.is_empty() {
            Ok(())
        } else {
            Err(RuntimeError::InvalidSnapshot(
                "a hydrology page belongs to no chunk",
            ))
        }
    }
}

fn resolver<'a>(
    stored: &'a Stored,
    handles: &'a BTreeMap<EventAddressV1, TraceId>,
) -> impl FnMut(u64) -> Result<TraceId, PersistenceError> + 'a {
    move |index| {
        usize::try_from(index)
            .ok()
            .and_then(|index| stored.dictionary.get(index))
            .map(|address| handles[address])
            .ok_or_else(|| PersistenceError::codec("a reference is outside its page dictionary"))
    }
}
