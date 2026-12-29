//! Prints what one committed tick moved and refused, one claim per line.

use causafera_core::EventAddressV1;
use causafera_runtime::HistoricalEvidence;
use causafera_types::ChartChunkCoord;

use super::{address_text, hex};

/// Prints up to `limit` claims of each kind, then how many there are.
pub(super) fn print(answer: &HistoricalEvidence, limit: usize) {
    let evidence = &answer.evidence;
    for claim in evidence.hydrology_transfers.iter().take(limit) {
        println!(
            "water kind={} source={} target={} requested={} accepted={} unaccepted={} transfer={} storage={}",
            claim.process_kind,
            compact(&(claim.source, claim.source_bucket)),
            compact(&(claim.target, claim.target_bucket)),
            claim.requested.get(),
            claim.accepted.get(),
            claim.unaccepted.get(),
            named(claim.transfer_event),
            named(claim.storage_event),
        );
    }
    for claim in evidence.thermal_transfers.iter().take(limit) {
        println!(
            "heat cell={} before={} after={} change={} material_rejected={}",
            at(claim.cell.chunk, claim.cell.cell_index),
            claim.pre_state.get(),
            claim.post_state.get(),
            named(claim.cell_change),
            claim.material.map_or(0, |material| material.rejected.get()),
        );
        for reservoir in &claim.reservoirs {
            println!(
                "reservoir id={} accepted={} rejected={} transfer={}",
                reservoir.id.raw(),
                reservoir.accepted_injection.get(),
                reservoir.rejected_injection.get(),
                named(reservoir.transfer_event),
            );
        }
    }
    for claim in evidence.material_contacts.iter().take(limit) {
        println!(
            "surface_contact surface={} before={} after={} transition={}",
            at(claim.id.chunk, claim.id.cell_index),
            claim.before_condition,
            claim.after_condition,
            address_text(claim.transition),
        );
    }
    for claim in evidence.material_gates.iter().take(limit) {
        println!(
            "surface_gate surface={} before={} after={} transition={}",
            at(claim.id.chunk, claim.id.cell_index),
            claim.before_active,
            claim.after_active,
            address_text(claim.transition),
        );
    }
    for claim in evidence.material_exchanges.iter().take(limit) {
        println!(
            "surface_heat surface={} before={} after={} flux={} transition={}",
            at(claim.id.chunk, claim.id.cell_index),
            claim.before_retained,
            claim.after_retained,
            claim.signed_flux,
            address_text(claim.transition),
        );
    }
    if let Some(balance) = evidence.hydrology_conservation {
        println!("water_balance residual={}", balance.residual());
    }
    if let Some(balance) = evidence.thermal_conservation {
        println!("heat_balance residual={}", balance.residual);
    }
    println!(
        "tick={} water_claims={} heat_claims={} contact_claims={} gate_claims={} surface_heat_claims={} commit={}",
        answer.tick,
        evidence.hydrology_transfers.len(),
        evidence.thermal_transfers.len(),
        evidence.material_contacts.len(),
        evidence.material_gates.len(),
        evidence.material_exchanges.len(),
        hex(&answer.commit_root),
    );
}

fn named(event: Option<EventAddressV1>) -> String {
    event.map_or_else(|| "none".to_owned(), address_text)
}

/// One cell as `chart/x,y,z/cell`.
fn at(place: ChartChunkCoord, cell: u16) -> String {
    let chunk = place.chunk;
    format!(
        "{}/{},{},{}/{cell}",
        place.chart.raw(),
        chunk.x,
        chunk.y,
        chunk.z
    )
}

/// A water carrier as one token.
fn compact(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}").replace(' ', "")
}
