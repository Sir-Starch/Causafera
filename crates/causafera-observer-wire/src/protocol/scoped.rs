//! Payloads of V10 sessions, which name events by address.
//!
//! An event is listed once in a table and cited by its one-based position, zero
//! being no event: most cells of a field share their last change.

use std::collections::BTreeMap;

use causafera_explanation::ExplanationReport;
use causafera_observer_api::{
    EventReference, ScopedFieldRaster, ScopedRuntimeSummary, ScopedWorldSnapshot,
};
use causafera_types::TraceId;

use super::{
    Cursor, WIRE_LEN, WIRE_VARINT, WireError, decode_explanation_report, decode_field_raster,
    decode_observer_snapshot, decode_world_snapshot, encode_explanation_report,
    encode_field_raster, encode_observer_snapshot, encode_world_snapshot, field_bytes,
    field_varint, to_u32, varint,
};

fn encode_event(event: &EventReference) -> Vec<u8> {
    let mut out = Vec::new();
    field_varint(&mut out, 1, event.completed_tick);
    field_varint(&mut out, 2, u64::from(event.stable_producer_id));
    field_varint(&mut out, 3, u64::from(event.operation_schema_id));
    field_varint(&mut out, 4, event.stable_subject_id);
    field_varint(&mut out, 5, u64::from(event.operation_ordinal));
    field_varint(&mut out, 6, u64::from(event.substage));
    out
}

fn decode_event(bytes: &[u8]) -> Result<EventReference, WireError> {
    let mut cursor = Cursor::new(bytes);
    // An absent scalar is zero, as proto3 writes it.
    let mut parts = [0_u64; 6];
    while !cursor.is_empty() {
        let (number, wire) = cursor.key()?;
        match (number, wire) {
            (1..=6, WIRE_VARINT) => parts[number as usize - 1] = cursor.varint()?,
            _ => cursor.skip(wire)?,
        }
    }
    let [tick, producer, operation, subject, ordinal, substage] = parts;
    Ok(EventReference {
        completed_tick: tick,
        stable_producer_id: to_u32(producer)?,
        operation_schema_id: to_u32(operation)?,
        stable_subject_id: subject,
        operation_ordinal: to_u32(ordinal)?,
        substage: u16::try_from(substage).map_err(|_| WireError::IntegerOverflow)?,
    })
}

pub fn encode_scoped_field_raster(scoped: &ScopedFieldRaster) -> Vec<u8> {
    let mut table = Vec::new();
    let mut listed = BTreeMap::new();
    let mut cite = |event: Option<EventReference>| {
        event.map_or(0, |event| {
            *listed.entry(event).or_insert_with(|| {
                table.push(event);
                table.len() as u64
            })
        })
    };
    let mut cells = Vec::new();
    for &event in &scoped.cell_events {
        varint(&mut cells, cite(event));
    }
    let generation = cite(scoped.generation_event);

    let mut out = Vec::new();
    field_bytes(&mut out, 1, &encode_field_raster(&scoped.raster));
    for event in &table {
        field_bytes(&mut out, 2, &encode_event(event));
    }
    if !cells.is_empty() {
        field_bytes(&mut out, 3, &cells);
    }
    field_varint(&mut out, 4, generation);
    out
}

pub fn decode_scoped_field_raster(bytes: &[u8]) -> Result<ScopedFieldRaster, WireError> {
    let mut cursor = Cursor::new(bytes);
    let mut raster = None;
    let mut table = Vec::new();
    let mut cells = None;
    let mut generation = None;
    while !cursor.is_empty() {
        let (number, wire) = cursor.key()?;
        match (number, wire) {
            (1, WIRE_LEN) => {
                if raster
                    .replace(decode_field_raster(cursor.bytes()?)?)
                    .is_some()
                {
                    return Err(WireError::DuplicateField(number));
                }
            }
            (2, WIRE_LEN) => table.push(decode_event(cursor.bytes()?)?),
            (3, WIRE_LEN) => {
                if cells.replace(cursor.bytes()?).is_some() {
                    return Err(WireError::DuplicateField(number));
                }
            }
            (4, WIRE_VARINT) => {
                if generation.replace(cursor.varint()?).is_some() {
                    return Err(WireError::DuplicateField(number));
                }
            }
            _ => cursor.skip(wire)?,
        }
    }
    let raster = raster.ok_or(WireError::MissingField(1))?;
    // Trace fields have no meaning in a history that names events by address.
    if !raster.cell_traces.is_empty() {
        return Err(WireError::UnexpectedFieldForSchema(11));
    }
    if raster.generation_trace != 0 {
        return Err(WireError::UnexpectedFieldForSchema(12));
    }

    let cited = |index: u64| match index {
        0 => Ok(None),
        index => usize::try_from(index - 1)
            .ok()
            .and_then(|position| table.get(position))
            .map(|&event| Some(event))
            .ok_or(WireError::UnknownEventIndex(index)),
    };
    let mut cell_events = Vec::new();
    if let Some(cells) = cells {
        let mut packed = Cursor::new(cells);
        while !packed.is_empty() {
            cell_events.push(cited(packed.varint()?)?);
        }
        // The lattice was already checked against its dimensions.
        let expected = raster.cell_count().unwrap_or(0);
        if cell_events.len() != expected {
            return Err(WireError::InvalidFieldRasterLattice {
                expected,
                received: cell_events.len(),
            });
        }
    }
    let generation_event = cited(generation.unwrap_or(0))?;
    Ok(ScopedFieldRaster {
        raster,
        cell_events,
        generation_event,
    })
}

pub fn encode_scoped_world_snapshot(scoped: &ScopedWorldSnapshot) -> Vec<u8> {
    let mut out = Vec::new();
    field_bytes(&mut out, 1, &encode_world_snapshot(&scoped.world));
    for event in &scoped.events {
        field_bytes(&mut out, 2, &encode_event(event));
    }
    field_varint(&mut out, 3, u64::from(scoped.audited));
    out
}

pub fn decode_scoped_world_snapshot(bytes: &[u8]) -> Result<ScopedWorldSnapshot, WireError> {
    let mut cursor = Cursor::new(bytes);
    let mut world = None;
    let mut events = Vec::new();
    let mut audited = None;
    while !cursor.is_empty() {
        let (number, wire) = cursor.key()?;
        match (number, wire) {
            (1, WIRE_LEN) => {
                if world
                    .replace(decode_world_snapshot(cursor.bytes()?)?)
                    .is_some()
                {
                    return Err(WireError::DuplicateField(number));
                }
            }
            (2, WIRE_LEN) => events.push(decode_event(cursor.bytes()?)?),
            (3, WIRE_VARINT) => {
                if audited.replace(cursor.varint()? != 0).is_some() {
                    return Err(WireError::DuplicateField(number));
                }
            }
            _ => cursor.skip(wire)?,
        }
    }
    let mut world = world.ok_or(WireError::MissingField(1))?;
    listed(world.event_fields_mut(), events.len())?;
    Ok(ScopedWorldSnapshot {
        world,
        events,
        audited: audited.unwrap_or(false),
    })
}

/// Every trace field present names an entry of the table.
fn listed(fields: Vec<&mut TraceId>, entries: usize) -> Result<(), WireError> {
    for position in fields.into_iter().map(|field| field.raw()) {
        if position == 0 || position > entries as u64 {
            return Err(WireError::UnknownEventIndex(position));
        }
    }
    Ok(())
}

pub fn encode_scoped_runtime_summary(scoped: &ScopedRuntimeSummary) -> Vec<u8> {
    let mut out = Vec::new();
    field_bytes(&mut out, 1, &encode_observer_snapshot(&scoped.summary));
    for event in &scoped.events {
        field_bytes(&mut out, 2, &encode_event(event));
    }
    field_bytes(&mut out, 3, &scoped.continuation_root);
    field_varint(&mut out, 4, scoped.counted_from_tick);
    out
}

pub fn decode_scoped_runtime_summary(bytes: &[u8]) -> Result<ScopedRuntimeSummary, WireError> {
    let mut cursor = Cursor::new(bytes);
    let mut summary = None;
    let mut events = Vec::new();
    let mut root = None;
    let mut counted_from = None;
    while !cursor.is_empty() {
        let (number, wire) = cursor.key()?;
        match (number, wire) {
            (1, WIRE_LEN) => {
                if summary
                    .replace(decode_observer_snapshot(cursor.bytes()?)?)
                    .is_some()
                {
                    return Err(WireError::DuplicateField(number));
                }
            }
            (2, WIRE_LEN) => events.push(decode_event(cursor.bytes()?)?),
            (3, WIRE_LEN) => {
                let held = cursor.bytes()?;
                let digest = <[u8; 32]>::try_from(held)
                    .map_err(|_| WireError::InvalidDigestLength(held.len()))?;
                if root.replace(digest).is_some() {
                    return Err(WireError::DuplicateField(number));
                }
            }
            (4, WIRE_VARINT) => {
                if counted_from.replace(cursor.varint()?).is_some() {
                    return Err(WireError::DuplicateField(number));
                }
            }
            _ => cursor.skip(wire)?,
        }
    }
    let mut summary = summary.ok_or(WireError::MissingField(1))?;
    // A V10 session numbers no events, so the legacy head means nothing here.
    if summary.latest_trace != TraceId::new(0) {
        return Err(WireError::UnexpectedFieldForSchema(1));
    }
    listed(summary.event_fields_mut(), events.len())?;
    Ok(ScopedRuntimeSummary {
        summary,
        continuation_root: root.ok_or(WireError::MissingField(3))?,
        counted_from_tick: counted_from.unwrap_or(0),
        events,
    })
}

/// A report whose evidence traces are one-based positions in `events`. Refused
/// if a claim cites past the table or the table is not strictly ascending.
pub fn encode_scoped_explanation(
    report: &ExplanationReport,
    events: &[EventReference],
) -> Result<Vec<u8>, WireError> {
    check_citations(report, events)?;
    let mut out = Vec::new();
    field_bytes(&mut out, 1, &encode_explanation_report(report));
    for event in events {
        field_bytes(&mut out, 2, &encode_event(event));
    }
    Ok(out)
}

/// The table is strictly ascending and every citation names an entry of it.
fn check_citations(report: &ExplanationReport, events: &[EventReference]) -> Result<(), WireError> {
    if !events.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(WireError::NonCanonicalOrder);
    }
    let cited = report
        .frames
        .iter()
        .flat_map(|frame| &frame.claims)
        .flat_map(|claim| &claim.evidence_traces);
    for position in cited.map(|trace| trace.raw()) {
        if position == 0 || position > events.len() as u64 {
            return Err(WireError::UnknownEventIndex(position));
        }
    }
    Ok(())
}

pub fn decode_scoped_explanation(
    bytes: &[u8],
) -> Result<(ExplanationReport, Vec<EventReference>), WireError> {
    let mut cursor = Cursor::new(bytes);
    let mut report = None;
    let mut events = Vec::new();
    while !cursor.is_empty() {
        let (number, wire) = cursor.key()?;
        match (number, wire) {
            (1, WIRE_LEN) => {
                if report
                    .replace(decode_explanation_report(cursor.bytes()?)?)
                    .is_some()
                {
                    return Err(WireError::DuplicateField(number));
                }
            }
            (2, WIRE_LEN) => events.push(decode_event(cursor.bytes()?)?),
            _ => cursor.skip(wire)?,
        }
    }
    let report = report.ok_or(WireError::MissingField(1))?;
    check_citations(&report, &events)?;
    Ok((report, events))
}
