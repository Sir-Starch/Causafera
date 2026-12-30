//! The spatial section, written carrier by carrier from the live state: terrain
//! is most of what a continuation holds besides hydrology. The bytes are those
//! of [`encode_spatial_section`](crate::snapshot_sections::encode_spatial_section)
//! over the references of its dictionary.

use std::collections::BTreeMap;

use causafera_core::CausalHandleTable;
use causafera_types::{ChartChunkCoord, TraceId};

use super::{Sliced, dictionary};
use crate::snapshot_sections::{encode_active_chunk, encode_terrain_carrier};
use crate::{RuntimeError, SpatialChunkSnapshot, TerrainCarrierAdapter};

/// `spatial` carries the active chunks; its carriers are taken from `carriers`.
pub(super) fn encode(
    spatial: &SpatialChunkSnapshot,
    carriers: &BTreeMap<ChartChunkCoord, TerrainCarrierAdapter>,
    table: &CausalHandleTable,
    anchored: bool,
    mut out: Sliced<'_, '_>,
) -> Result<(), RuntimeError> {
    let mut handles: Vec<TraceId> = spatial
        .active_chunks
        .iter()
        .filter_map(|chunk| chunk.last_transition)
        .collect();
    for carrier in carriers.values() {
        let provenance = carrier.terrain.provenance();
        handles.push(provenance.generation_trace());
        handles.extend_from_slice(provenance.causal_inputs());
    }
    let (entries, index) = dictionary(&handles, table, anchored)?;
    drop(handles);
    out.dictionary(&entries)?;

    let chunks = spatial.active_chunks.len() as u64;
    out.write(&|enc| enc.write_u64(chunks))?;
    for chunk in &spatial.active_chunks {
        let mut chunk = *chunk;
        // Every handle of this section was resolved above.
        chunk.last_transition = chunk.last_transition.map(|held| TraceId::new(index[&held]));
        out.write(&|enc| encode_active_chunk(enc, &chunk))?;
    }
    let count = carriers.len() as u64;
    out.write(&|enc| enc.write_u64(count))?;
    for carrier in carriers.values() {
        let mut carrier = carrier.export_snapshot();
        carrier.generation_trace = TraceId::new(index[&carrier.generation_trace]);
        for input in &mut carrier.causal_inputs {
            *input = TraceId::new(index[input]);
        }
        out.write(&|enc| encode_terrain_carrier(enc, &carrier))?;
    }
    out.finish()
}
