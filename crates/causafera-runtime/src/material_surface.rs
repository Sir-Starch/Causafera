use crate::*;
use causafera_core::*;
use causafera_domains::*;
use causafera_perception::{PhysicalSignal, SignalMagnitude};
use causafera_types::*;
use std::collections::{BTreeMap, BTreeSet};

use causafera_types::{CHUNK_SIZE, ChartChunkCoord, SimulationTime, TraceId};

pub const MAX_MATERIAL_SURFACE_TRANSITIONS: usize = 128;
pub(crate) const MATERIAL_SURFACE_TRANSITION_EVIDENCE_SCHEMA: EvidenceSchemaId =
    EvidenceSchemaId::new(0x4D53_0001);
pub(crate) const MATERIAL_SURFACE_GATE_EVIDENCE_SCHEMA: EvidenceSchemaId =
    EvidenceSchemaId::new(0x4D53_0002);
pub(crate) const MATERIAL_SURFACE_THERMAL_EVIDENCE_SCHEMA: EvidenceSchemaId =
    EvidenceSchemaId::new(0x4D53_0003);
pub(crate) const MATERIAL_SURFACE_EVIDENCE_VERSION: EvidenceSchemaVersion =
    EvidenceSchemaVersion::new(1, 0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaterialSurfaceId {
    pub chunk: ChartChunkCoord,
    pub cell_index: u16,
}

impl MaterialSurfaceId {
    pub const fn new(chunk: ChartChunkCoord, cell_index: u16) -> Self {
        Self { chunk, cell_index }
    }

    pub const fn is_within_extent(self, extent: u8) -> bool {
        let side = extent as u16;
        self.cell_index < side.saturating_mul(side).saturating_mul(side)
    }

    pub const fn has_valid_cell_ordinal(self) -> bool {
        self.is_within_extent(CHUNK_SIZE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceManaGate {
    pub active: bool,
    pub last_transition: Option<TraceId>,
}

/// A material surface's conserved, bounded retained-heat state (`TODO-THERMAL-002`). Exchanges
/// energy with the surface's co-located `ThermalField` cell inside the same atomic thermal batch
/// that already diffuses cell-to-cell energy; see `plans/thermal-material-surface-coupling.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceThermalState {
    pub retained_energy: ThermalEnergy,
    /// `None` until the surface's first non-zero thermal exchange.
    pub last_exchange: Option<TraceId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurface {
    pub condition: i64,
    pub contact_count: u64,
    pub last_transition: TraceId,
    pub last_contact_trace: Option<TraceId>,
    pub gate: MaterialSurfaceManaGate,
    pub thermal: MaterialSurfaceThermalState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceRecordSnapshot {
    pub id: MaterialSurfaceId,
    pub surface: MaterialSurface,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceSnapshot {
    pub records: Vec<MaterialSurfaceRecordSnapshot>,
    pub pending_physical_changes: Vec<MaterialSurfaceId>,
    pub transitions: Vec<MaterialSurfaceTransition>,
    pub gate_transitions: Vec<MaterialSurfaceGateTransition>,
    pub thermal_transitions: Vec<MaterialSurfaceThermalTransition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceTransition {
    pub id: MaterialSurfaceId,
    pub occurred_at: SimulationTime,
    pub before_condition: i64,
    pub after_condition: i64,
    pub mana_total: i64,
    pub contact_trace: Option<TraceId>,
    pub mana_effect_trace: Option<TraceId>,
    pub transition_trace: TraceId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceGateTransition {
    pub id: MaterialSurfaceId,
    pub occurred_at: SimulationTime,
    pub before_active: bool,
    pub after_active: bool,
    pub local_mana_before: i64,
    pub local_mana_after: i64,
    pub local_mana_trace: TraceId,
    pub contact_trace: Option<TraceId>,
    pub transition_trace: TraceId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSurfaceThermalTransition {
    pub id: MaterialSurfaceId,
    pub occurred_at: SimulationTime,
    pub before_retained: i64,
    pub after_retained: i64,
    pub cell_pre_state: i64,
    pub signed_flux: i64,
    pub cell_trace: TraceId,
    pub transition_trace: TraceId,
}
pub(crate) fn validate_material_surface_object_ids(
    ids: impl Iterator<Item = MaterialSurfaceId>,
) -> Result<(), RuntimeError> {
    let mut object_ids = BTreeSet::new();
    for id in ids {
        if !object_ids.insert(material_surface_object_id(id)) {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface object ID collision",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_mana_cell_object_ids(fields: &ManaFieldSet) -> Result<(), RuntimeError> {
    let mut object_ids = BTreeSet::new();
    for (chunk, field) in fields.fields() {
        for index in 0..field.intensity().len() {
            let cell_index = u16::try_from(index)
                .map_err(|_| RuntimeError::InvalidSnapshot("mana field cell index exceeds u16"))?;
            if !object_ids.insert(cell_object_id(*chunk, cell_index)) {
                return Err(RuntimeError::InvalidSnapshot(
                    "mana cell object ID collision",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_material_surface_transition(
    traces: &CausalTraceStore,
    transition: &MaterialSurfaceTransition,
) -> Result<(), RuntimeError> {
    let event = traces
        .event(transition.transition_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    if event.time() != transition.occurred_at {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface transition time does not match anchor",
        ));
    }
    match (transition.contact_trace, transition.mana_effect_trace) {
        (None, None) => {
            if event.kind() != EventKindId::new(MATERIAL_SURFACE_BOOTSTRAP_EVENT_KIND)
                || event.phase() != Phase::Lifecycle
                || transition.mana_total != 0
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "material surface bootstrap transition has invalid lifecycle semantics",
                ));
            }
        }
        (Some(contact_trace), None) => {
            if contact_trace != transition.transition_trace
                || event.kind() != EventKindId::new(MATERIAL_SURFACE_CONTACT_EVENT_KIND)
                || event.phase() != Phase::Action
                || transition.mana_total != 0
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "material surface contact anchor is not an actor contact",
                ));
            }
        }
        (Some(contact_trace), Some(mana_effect_trace)) => {
            if mana_effect_trace != transition.transition_trace
                || event.kind() != EventKindId::new(MATERIAL_SURFACE_MANA_EVENT_KIND)
                || event.phase() != Phase::Mana
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "material surface mana anchor is not a mana effect",
                ));
            }
            if !event.causes().contains(&contact_trace) {
                return Err(RuntimeError::InvalidSnapshot(
                    "material surface mana anchor does not cite contact trace",
                ));
            }
        }
        (None, Some(_)) => {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface mana transition is missing a contact anchor",
            ));
        }
    }
    let material_effect = event
        .effects()
        .iter()
        .find(|effect| {
            effect.target().object_kind() == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                && effect.target().object_id() == material_surface_object_id(transition.id)
        })
        .ok_or(RuntimeError::InvalidSnapshot(
            "material surface transition effect target does not match surface",
        ))?;
    if material_effect.target().property()
        != StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface transition effect property is not condition",
        ));
    }
    if !material_surface_fingerprint_matches_condition(
        material_effect.before(),
        transition.before_condition,
    ) || !material_surface_fingerprint_matches_condition(
        material_effect.after(),
        transition.after_condition,
    ) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface transition effect fingerprint does not match declared condition",
        ));
    }
    let before_contact_count = material_surface_fingerprint_contact_count(material_effect.before());
    let after_contact_count = material_surface_fingerprint_contact_count(material_effect.after());
    let contact_count_is_valid = match (transition.contact_trace, transition.mana_effect_trace) {
        (None, None) => before_contact_count == 0 && after_contact_count == 0,
        (Some(_), None) => after_contact_count == before_contact_count.saturating_add(1),
        (Some(_), Some(_)) => after_contact_count == before_contact_count,
        (None, Some(_)) => false,
    };
    if !contact_count_is_valid {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface transition effect has invalid contact count semantics",
        ));
    }
    if transition.mana_effect_trace.is_some() {
        validate_material_surface_mana_contact_parent(traces, transition, material_effect)?;
    }
    Ok(())
}

pub(crate) fn validate_material_surface_last_transition(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    surface: MaterialSurface,
) -> Result<(), RuntimeError> {
    let event = traces
        .event(surface.last_transition)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    let material_effect = event
        .effects()
        .iter()
        .find(|effect| {
            effect.target().object_kind() == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                && effect.target().object_id() == material_surface_object_id(id)
        })
        .ok_or(RuntimeError::InvalidSnapshot(
            "material surface last transition effect target does not match surface",
        ))?;
    if material_effect.target().property()
        != StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface last transition effect property is not condition",
        ));
    }
    if material_effect.after() != material_surface_fingerprint(surface) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface last transition effect does not match persisted surface",
        ));
    }
    let before_contact_count = material_surface_fingerprint_contact_count(material_effect.before());
    let after_contact_count = material_surface_fingerprint_contact_count(material_effect.after());
    let semantics_are_valid = match event.kind().raw() {
        MATERIAL_SURFACE_BOOTSTRAP_EVENT_KIND => {
            event.phase() == Phase::Lifecycle
                && material_effect.before()
                    == material_surface_fingerprint(MaterialSurface {
                        condition: 0,
                        contact_count: 0,
                        last_transition: TraceId::new(0),
                        last_contact_trace: None,
                        gate: MaterialSurfaceManaGate {
                            active: false,
                            last_transition: None,
                        },
                        thermal: bootstrap_material_surface_thermal_state(),
                    })
                && before_contact_count == 0
                && after_contact_count == 0
        }
        MATERIAL_SURFACE_CONTACT_EVENT_KIND => {
            event.phase() == Phase::Action
                && after_contact_count == before_contact_count.saturating_add(1)
        }
        MATERIAL_SURFACE_MANA_EVENT_KIND => {
            event.phase() == Phase::Mana && after_contact_count == before_contact_count
        }
        _ => false,
    };
    if !semantics_are_valid {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface last transition has invalid event semantics",
        ));
    }
    if event.kind() == EventKindId::new(MATERIAL_SURFACE_MANA_EVENT_KIND) {
        let contact_event = event
            .causes()
            .iter()
            .find_map(|trace| {
                let candidate = traces.event(*trace).ok()??;
                (candidate.kind() == EventKindId::new(MATERIAL_SURFACE_CONTACT_EVENT_KIND)
                    && candidate.phase() == Phase::Action)
                    .then_some(candidate)
            })
            .ok_or(RuntimeError::InvalidSnapshot(
                "material surface last mana transition has no contact parent",
            ))?;
        let contact_effect = contact_event
            .effects()
            .iter()
            .find(|effect| {
                effect.target().object_kind()
                    == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                    && effect.target().object_id() == material_surface_object_id(id)
                    && effect.target().property()
                        == StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
            })
            .ok_or(RuntimeError::InvalidSnapshot(
                "material surface last mana transition contact parent does not target surface",
            ))?;
        if material_surface_fingerprint_contact_count(contact_effect.after())
            != material_surface_fingerprint_contact_count(contact_effect.before()).saturating_add(1)
        {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface last mana transition has invalid contact parent",
            ));
        }
        let has_condition_parent = event.causes().iter().any(|trace| {
            traces
                .event(*trace)
                .ok()
                .flatten()
                .is_some_and(|candidate| {
                    candidate.effects().iter().any(|effect| {
                        effect.target().object_kind()
                            == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                            && effect.target().object_id() == material_surface_object_id(id)
                            && effect.target().property()
                                == StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
                            && effect.after() == material_effect.before()
                    })
                })
        });
        if !has_condition_parent {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface last mana transition has no matching condition parent",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_material_surface_last_contact_trace(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    surface: MaterialSurface,
) -> Result<(), RuntimeError> {
    match (surface.contact_count, surface.last_contact_trace) {
        (0, None) => Ok(()),
        (0, Some(_)) => Err(RuntimeError::InvalidSnapshot(
            "uncontacted material surface has a contact trace",
        )),
        (_, None) => Err(RuntimeError::InvalidSnapshot(
            "contacted material surface is missing a contact trace",
        )),
        (contact_count, Some(trace)) => {
            let event = traces
                .event(trace)?
                .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
            let effect = event
                .effects()
                .iter()
                .find(|effect| {
                    effect.target().object_kind()
                        == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                        && effect.target().object_id() == material_surface_object_id(id)
                        && effect.target().property()
                            == StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
                })
                .ok_or(RuntimeError::InvalidSnapshot(
                    "contact trace does not target material surface condition",
                ))?;
            if event.kind() != EventKindId::new(MATERIAL_SURFACE_CONTACT_EVENT_KIND)
                || event.phase() != Phase::Action
                || material_surface_fingerprint_contact_count(effect.after()) != contact_count
                || material_surface_fingerprint_contact_count(effect.before())
                    != contact_count.saturating_sub(1)
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "contact trace does not match persisted material contact count",
                ));
            }
            Ok(())
        }
    }
}

pub(crate) fn validate_material_surface_gate_state(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    surface: MaterialSurface,
) -> Result<(), RuntimeError> {
    if surface.contact_count == 0 && surface.gate.last_transition.is_some() {
        return Err(RuntimeError::InvalidSnapshot(
            "uncontacted material surface has a gate transition",
        ));
    }
    let Some(trace) = surface.gate.last_transition else {
        return if surface.gate.active {
            Err(RuntimeError::InvalidSnapshot(
                "active material surface gate is missing a transition",
            ))
        } else {
            Ok(())
        };
    };
    let event = traces
        .event(trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    let object_id = material_surface_object_id(id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    let gate_property = StatePropertyId::new(MATERIAL_SURFACE_MANA_GATE_PROPERTY);
    let gate_effects: Vec<_> = event
        .effects()
        .iter()
        .filter(|effect| {
            effect.target().object_kind() == object_kind
                && effect.target().property() == gate_property
        })
        .collect();
    if gate_effects.len() != 1 || gate_effects[0].target().object_id() != object_id {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition does not target gate property exactly once",
        ));
    }
    if event.effects().iter().any(|effect| {
        effect.target().object_kind() == object_kind && effect.target().object_id() != object_id
    }) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate event contains cross-surface effects",
        ));
    }
    let gate_effect = gate_effects[0];
    let expected_before = material_surface_gate_fingerprint(!surface.gate.active);
    let expected_after = material_surface_gate_fingerprint(surface.gate.active);
    if event.kind() != EventKindId::new(MATERIAL_SURFACE_MANA_EVENT_KIND)
        || event.phase() != Phase::Mana
        || gate_effect.before() != expected_before
        || gate_effect.after() != expected_after
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate state does not match its transition",
        ));
    }
    if traces
        .latest_matching_event_before(
            CausalTarget::new(object_kind, object_id, gate_property),
            TraceId::new(u64::MAX),
        )?
        .is_some_and(|candidate| candidate.trace_id() > trace)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate state is not the latest gate transition",
        ));
    }
    Ok(())
}

pub(crate) fn validate_material_surface_thermal_state(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    surface: MaterialSurface,
    material_thermal_capacity: i64,
) -> Result<(), RuntimeError> {
    if surface.thermal.retained_energy.get() > material_thermal_capacity {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface retained energy exceeds capacity",
        ));
    }
    let Some(trace) = surface.thermal.last_exchange else {
        return if surface.thermal.retained_energy != ThermalEnergy::ZERO {
            Err(RuntimeError::InvalidSnapshot(
                "material surface has retained energy but no exchange transition",
            ))
        } else {
            Ok(())
        };
    };
    let event = traces
        .event(trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    let object_id = material_surface_object_id(id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    let thermal_property = StatePropertyId::new(MATERIAL_SURFACE_THERMAL_RETAINED_PROPERTY);
    let thermal_effects: Vec<_> = event
        .effects()
        .iter()
        .filter(|effect| {
            effect.target().object_kind() == object_kind
                && effect.target().property() == thermal_property
        })
        .collect();
    if thermal_effects.len() != 1 || thermal_effects[0].target().object_id() != object_id {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal transition does not target thermal property exactly once",
        ));
    }
    if event.effects().iter().any(|effect| {
        effect.target().object_kind() == object_kind && effect.target().object_id() != object_id
    }) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal event contains cross-surface effects",
        ));
    }
    if event.kind() != EventKindId::new(MATERIAL_SURFACE_THERMAL_EXCHANGE_EVENT_KIND)
        || event.phase() != Phase::Physics
        || thermal_effects[0].after()
            != material_surface_thermal_fingerprint(surface.thermal.retained_energy)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal state does not match its transition",
        ));
    }
    if traces
        .latest_matching_event_before(
            CausalTarget::new(object_kind, object_id, thermal_property),
            TraceId::new(u64::MAX),
        )?
        .is_some_and(|candidate| candidate.trace_id() > trace)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal state is not the latest thermal transition",
        ));
    }
    Ok(())
}

fn prior_material_surface_thermal_trace(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    before: TraceId,
) -> Result<Option<TraceId>, RuntimeError> {
    let object_id = material_surface_object_id(id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    let thermal_property = StatePropertyId::new(MATERIAL_SURFACE_THERMAL_RETAINED_PROPERTY);
    Ok(traces
        .latest_matching_event_before(
            CausalTarget::new(object_kind, object_id, thermal_property),
            before,
        )?
        .map(|event| event.trace_id()))
}

pub(crate) fn validate_material_surface_thermal_transition_history(
    traces: &CausalTraceStore,
    surfaces: &BTreeMap<MaterialSurfaceId, MaterialSurface>,
    thermal_transitions: &[MaterialSurfaceThermalTransition],
) -> Result<(), RuntimeError> {
    for transition in thermal_transitions {
        if !surfaces.contains_key(&transition.id) {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface thermal transition references unknown surface",
            ));
        }
        let event = traces
            .event(transition.transition_trace)?
            .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
        let mut expected_causes = BTreeSet::new();
        expected_causes.insert(transition.cell_trace);
        if let Some(prior) = prior_material_surface_thermal_trace(
            traces,
            transition.id,
            transition.transition_trace,
        )? {
            expected_causes.insert(prior);
        }
        let expected_causes: Vec<TraceId> = expected_causes.into_iter().collect();
        if event.causes() != expected_causes {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface thermal transition has incorrect causal parent set",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_material_surface_thermal_transition(
    traces: &CausalTraceStore,
    transition: &MaterialSurfaceThermalTransition,
) -> Result<(), RuntimeError> {
    let event = traces
        .event(transition.transition_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    if event.kind() != EventKindId::new(MATERIAL_SURFACE_THERMAL_EXCHANGE_EVENT_KIND)
        || event.phase() != Phase::Physics
        || event.time() != transition.occurred_at
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal transition has invalid event semantics",
        ));
    }
    let object_id = material_surface_object_id(transition.id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    let thermal_property = StatePropertyId::new(MATERIAL_SURFACE_THERMAL_RETAINED_PROPERTY);
    if event.effects().len() != 1 {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal transition must have exactly one effect",
        ));
    }
    let thermal_effect = event
        .effects()
        .iter()
        .find(|effect| {
            effect.target().object_kind() == object_kind
                && effect.target().object_id() == object_id
                && effect.target().property() == thermal_property
        })
        .ok_or(RuntimeError::InvalidSnapshot(
            "material surface thermal transition is missing its thermal effect",
        ))?;
    if thermal_effect.before() != fingerprint_i64(0x0D04, transition.before_retained)
        || thermal_effect.after() != fingerprint_i64(0x0D04, transition.after_retained)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal transition effect does not match record",
        ));
    }
    if !event.causes().contains(&transition.cell_trace) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal transition does not cite its cell trace",
        ));
    }
    let cell_event = traces
        .event(transition.cell_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    if !matches!(
        cell_event.kind().raw(),
        THERMAL_FIELD_BOOTSTRAP_EVENT_KIND
            | THERMAL_CELL_CHANGE_EVENT_KIND
            | THERMAL_RESERVOIR_TRANSFER_EVENT_KIND
    ) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface thermal transition cell trace is not a thermal event",
        ));
    }
    Ok(())
}

fn expected_gate_transition_causes(
    transition: &MaterialSurfaceGateTransition,
    prior_gate_trace: Option<TraceId>,
    prior_condition_trace: Option<TraceId>,
) -> Result<Vec<TraceId>, RuntimeError> {
    let mut causes = BTreeSet::new();
    causes.insert(transition.local_mana_trace);
    if let Some(trace) = prior_gate_trace {
        causes.insert(trace);
    }
    if transition.after_active {
        let Some(contact_trace) = transition.contact_trace else {
            return Err(RuntimeError::InvalidSnapshot(
                "rising material surface gate transition is missing contact trace",
            ));
        };
        causes.insert(contact_trace);
        if let Some(prior_condition) = prior_condition_trace
            && prior_condition != contact_trace
        {
            causes.insert(prior_condition);
        }
    }
    Ok(causes.into_iter().collect())
}

fn prior_material_surface_gate_trace(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    before: TraceId,
) -> Result<Option<TraceId>, RuntimeError> {
    let object_id = material_surface_object_id(id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    let gate_property = StatePropertyId::new(MATERIAL_SURFACE_MANA_GATE_PROPERTY);
    Ok(traces
        .latest_matching_event_before(
            CausalTarget::new(object_kind, object_id, gate_property),
            before,
        )?
        .map(|event| event.trace_id()))
}

fn prior_material_surface_condition_trace(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    before: TraceId,
) -> Result<Option<TraceId>, RuntimeError> {
    let object_id = material_surface_object_id(id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    let condition_property = StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY);
    Ok(traces
        .latest_matching_event_before(
            CausalTarget::new(object_kind, object_id, condition_property),
            before,
        )?
        .map(|event| event.trace_id()))
}

pub(crate) fn validate_material_surface_gate_transition_history(
    traces: &CausalTraceStore,
    surfaces: &BTreeMap<MaterialSurfaceId, MaterialSurface>,
    _material_transitions: &[MaterialSurfaceTransition],
    gate_transitions: &[MaterialSurfaceGateTransition],
) -> Result<(), RuntimeError> {
    for transition in gate_transitions {
        if !surfaces.contains_key(&transition.id) {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface gate transition references unknown surface",
            ));
        }
        let event = traces
            .event(transition.transition_trace)?
            .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
        let prior_condition_trace = if transition.after_active {
            prior_material_surface_condition_trace(
                traces,
                transition.id,
                transition.transition_trace,
            )?
        } else {
            None
        };
        let prior_gate_trace =
            prior_material_surface_gate_trace(traces, transition.id, transition.transition_trace)?;
        let expected_causes =
            expected_gate_transition_causes(transition, prior_gate_trace, prior_condition_trace)?;
        if event.causes() != expected_causes {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface gate transition has incorrect causal parent set",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_material_surface_gate_transition(
    traces: &CausalTraceStore,
    material_transitions: &[MaterialSurfaceTransition],
    transition: &MaterialSurfaceGateTransition,
) -> Result<(), RuntimeError> {
    let event = traces
        .event(transition.transition_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    if event.kind() != EventKindId::new(MATERIAL_SURFACE_MANA_EVENT_KIND)
        || event.phase() != Phase::Mana
        || event.time() != transition.occurred_at
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition has invalid event semantics",
        ));
    }
    let gate_effect = event
        .effects()
        .iter()
        .find(|effect| {
            effect.target().object_kind() == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                && effect.target().object_id() == material_surface_object_id(transition.id)
                && effect.target().property()
                    == StatePropertyId::new(MATERIAL_SURFACE_MANA_GATE_PROPERTY)
        })
        .ok_or(RuntimeError::InvalidSnapshot(
            "material surface gate transition is missing its gate effect",
        ))?;
    if gate_effect.before() != material_surface_gate_fingerprint(transition.before_active)
        || gate_effect.after() != material_surface_gate_fingerprint(transition.after_active)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition gate effect does not match record",
        ));
    }
    let object_id = material_surface_object_id(transition.id);
    let object_kind = StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND);
    if event.effects().iter().any(|effect| {
        effect.target().object_kind() == object_kind && effect.target().object_id() != object_id
    }) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition event contains cross-surface effects",
        ));
    }
    validate_local_mana_transition(traces, transition)?;
    if !event.causes().contains(&transition.local_mana_trace) {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition does not cite local mana trace",
        ));
    }
    match (
        transition.before_active,
        transition.after_active,
        transition.contact_trace,
    ) {
        (false, true, Some(contact_trace)) => {
            if !event.causes().contains(&contact_trace) {
                return Err(RuntimeError::InvalidSnapshot(
                    "rising material surface gate transition does not cite contact trace",
                ));
            }
            validate_material_surface_last_contact_event(traces, transition.id, contact_trace)?;
            if event.effects().len() != 2
                || !material_transitions.iter().any(|condition| {
                    condition.id == transition.id
                        && condition.transition_trace == transition.transition_trace
                        && condition.mana_effect_trace == Some(transition.transition_trace)
                })
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "rising material surface gate transition is missing condition evidence",
                ));
            }
        }
        (true, false, None) if event.effects().len() == 1 => {}
        _ => {
            return Err(RuntimeError::InvalidSnapshot(
                "material surface gate transition has invalid rising or falling shape",
            ));
        }
    }
    Ok(())
}

fn validate_material_surface_last_contact_event(
    traces: &CausalTraceStore,
    id: MaterialSurfaceId,
    trace: TraceId,
) -> Result<(), RuntimeError> {
    let event = traces
        .event(trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    if event.kind() != EventKindId::new(MATERIAL_SURFACE_CONTACT_EVENT_KIND)
        || event.phase() != Phase::Action
        || !event.effects().iter().any(|effect| {
            effect.target().object_kind() == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                && effect.target().object_id() == material_surface_object_id(id)
                && effect.target().property()
                    == StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
        })
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition contact trace is invalid",
        ));
    }
    Ok(())
}

fn validate_local_mana_transition(
    traces: &CausalTraceStore,
    transition: &MaterialSurfaceGateTransition,
) -> Result<(), RuntimeError> {
    let event = traces
        .event(transition.local_mana_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    let object_id = cell_object_id(transition.id.chunk, transition.id.cell_index);
    let ordinary = event.kind() == EventKindId::new(MANA_EVENT_KIND)
        && event.phase() == Phase::Mana
        && event.effects().iter().any(|effect| {
            effect.target().object_kind() == StateObjectKindId::new(MANA_OBJECT_KIND)
                && effect.target().object_id() == object_id
                && effect.target().property() == StatePropertyId::new(MANA_PROPERTY)
                && effect.before() == fingerprint_i64(0x0301, transition.local_mana_before)
                && effect.after() == fingerprint_i64(0x0301, transition.local_mana_after)
        });
    let source = event.kind() == EventKindId::new(EXPERIMENT_RECIPE_MANA_SOURCE_EVENT_KIND)
        && event.phase() == Phase::Mana
        && event.effects().iter().any(|effect| {
            effect.target().object_kind()
                == StateObjectKindId::new(EXPERIMENT_RECIPE_MANA_SOURCE_OBJECT_KIND)
                && effect.target().object_id() == object_id
                && effect.target().property()
                    == StatePropertyId::new(EXPERIMENT_RECIPE_MANA_SOURCE_PROPERTY)
                && effect.before() == fingerprint_i64(0x0302, transition.local_mana_before)
                && effect.after() == fingerprint_i64(0x0302, transition.local_mana_after)
        });
    if ordinary || source {
        Ok(())
    } else {
        Err(RuntimeError::InvalidSnapshot(
            "material surface gate transition local mana evidence is invalid",
        ))
    }
}

pub(crate) fn material_surface_mana_transition_evidence(
    traces: &CausalTraceStore,
    receipts: &[ExperimentRecipeManaSourceReceipt],
    transition: &MaterialSurfaceTransition,
) -> (Option<TraceId>, Option<i64>, Option<i64>) {
    let Some(mana_effect_trace) = transition.mana_effect_trace else {
        return (None, None, None);
    };
    let Some(mana_effect_event) = traces.event(mana_effect_trace).ok().flatten() else {
        return (None, None, None);
    };
    let Some(mana_transition_trace) = mana_effect_event.causes().iter().copied().find(|cause| {
        traces.event(*cause).ok().flatten().is_some_and(|ev| {
            ev.kind() == EventKindId::new(MANA_EVENT_KIND)
                || ev.kind() == EventKindId::new(EXPERIMENT_RECIPE_MANA_SOURCE_EVENT_KIND)
        })
    }) else {
        return (None, None, None);
    };
    let receipt = receipts
        .iter()
        .find(|receipt| receipt.source_trace == mana_transition_trace);
    (
        Some(mana_transition_trace),
        receipt.map(|receipt| receipt.before_intensity),
        receipt.map(|receipt| receipt.after_intensity),
    )
}

fn validate_material_surface_mana_contact_parent(
    traces: &CausalTraceStore,
    mana_transition: &MaterialSurfaceTransition,
    mana_effect: &CausalEffect,
) -> Result<(), RuntimeError> {
    let contact_trace = mana_transition
        .contact_trace
        .ok_or(RuntimeError::InvalidSnapshot(
            "material surface mana transition is missing a contact anchor",
        ))?;
    let contact_event = traces
        .event(contact_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    if contact_event.phase() != Phase::Action
        || contact_event.kind() != EventKindId::new(MATERIAL_SURFACE_CONTACT_EVENT_KIND)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface mana contact parent is not an actor contact",
        ));
    }
    let contact_effect = contact_event
        .effects()
        .iter()
        .find(|effect| {
            effect.target().object_kind() == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                && effect.target().object_id() == material_surface_object_id(mana_transition.id)
                && effect.target().property()
                    == StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
        })
        .ok_or(RuntimeError::InvalidSnapshot(
            "material surface mana contact parent does not target declared condition",
        ))?;
    if material_surface_fingerprint_contact_count(contact_effect.after())
        != material_surface_fingerprint_contact_count(contact_effect.before()).saturating_add(1)
    {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface mana contact parent has invalid contact count semantics",
        ));
    }
    let mana_event = traces
        .event(mana_transition.transition_trace)?
        .ok_or(RuntimeError::InvalidSnapshot("unknown trace reference"))?;
    let has_condition_parent = mana_event.causes().iter().any(|trace| {
        traces.event(*trace).ok().flatten().is_some_and(|ev| {
            ev.effects().iter().any(|effect| {
                effect.target().object_kind()
                    == StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND)
                    && effect.target().object_id() == material_surface_object_id(mana_transition.id)
                    && effect.target().property()
                        == StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY)
                    && effect.after() == mana_effect.before()
            })
        })
    });
    if !has_condition_parent {
        return Err(RuntimeError::InvalidSnapshot(
            "material surface mana transition has no matching prior condition parent",
        ));
    }
    Ok(())
}

fn material_surface_fingerprint_matches_condition(
    fingerprint: StateFingerprint,
    condition: i64,
) -> bool {
    material_surface_fingerprint(MaterialSurface {
        condition,
        contact_count: material_surface_fingerprint_contact_count(fingerprint),
        last_transition: TraceId::new(0),
        last_contact_trace: None,
        gate: MaterialSurfaceManaGate {
            active: false,
            last_transition: None,
        },
        thermal: bootstrap_material_surface_thermal_state(),
    }) == fingerprint
}

fn material_surface_fingerprint_contact_count(fingerprint: StateFingerprint) -> u64 {
    let bytes = fingerprint.bytes();
    let mut encoded = [0_u8; 8];
    encoded.copy_from_slice(&bytes[16..24]);
    u64::from_le_bytes(encoded)
}

pub(crate) fn material_surface_object_id(id: MaterialSurfaceId) -> u64 {
    cell_object_id(id.chunk, id.cell_index)
}

pub(crate) fn material_surface_fingerprint(surface: MaterialSurface) -> StateFingerprint {
    fingerprint_pair(
        0x0D01,
        surface.condition,
        i64::try_from(surface.contact_count).unwrap_or(i64::MAX),
    )
}

pub(crate) fn material_surface_gate_fingerprint(active: bool) -> StateFingerprint {
    fingerprint_u64(0x0D03, u64::from(active))
}

pub(crate) fn material_surface_thermal_fingerprint(
    retained_energy: ThermalEnergy,
) -> StateFingerprint {
    fingerprint_i64(0x0D04, retained_energy.get())
}

fn bootstrap_material_surface_thermal_state() -> MaterialSurfaceThermalState {
    MaterialSurfaceThermalState {
        retained_energy: ThermalEnergy::ZERO,
        last_exchange: None,
    }
}

pub(crate) fn commit_material_surface_bootstrap_event(
    state: &mut RuntimeState,
    stage: HistoricalStageId,
    ordinal: u64,
    id: MaterialSurfaceId,
    initial_condition: i64,
) -> Result<TraceId, RuntimeError> {
    let before = MaterialSurface {
        condition: 0,
        contact_count: 0,
        last_transition: state.latest_physical_trace,
        last_contact_trace: None,
        gate: MaterialSurfaceManaGate {
            active: false,
            last_transition: None,
        },
        thermal: bootstrap_material_surface_thermal_state(),
    };
    let after = MaterialSurface {
        condition: initial_condition,
        contact_count: 0,
        last_transition: state.latest_physical_trace,
        last_contact_trace: None,
        gate: MaterialSurfaceManaGate {
            active: false,
            last_transition: None,
        },
        thermal: bootstrap_material_surface_thermal_state(),
    };
    let event = CausalEventProposal::new(
        EventProposalKey::new(BOOTSTRAP_SYSTEM_ID, stage.raw(), ordinal),
        EventKindId::new(MATERIAL_SURFACE_BOOTSTRAP_EVENT_KIND),
        vec![state.latest_physical_trace],
        vec![CausalEffect::new(
            CausalTarget::new(
                StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND),
                material_surface_object_id(id),
                StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY),
            ),
            material_surface_fingerprint(before),
            material_surface_fingerprint(after),
        )?],
    )?;
    let trace = state
        .traces
        .commit_batch(SimulationTime::new(0), Phase::Lifecycle, vec![event])?[0];
    state.set_latest_physical_trace(trace);
    Ok(trace)
}

pub(crate) fn commit_material_surface_contact_events(
    state: &mut RuntimeState,
    time: SimulationTime,
    ordinal: u64,
    actor: &ActorState,
    proposal: MaterialSurfaceContactProposal,
) -> Result<TraceId, RuntimeError> {
    let event = CausalEventProposal::new(
        EventProposalKey::new(ACTOR_ACTION_SYSTEM_ID, proposal.actor.raw(), ordinal),
        EventKindId::new(MATERIAL_SURFACE_CONTACT_EVENT_KIND),
        proposal.causes,
        vec![
            CausalEffect::new(
                CausalTarget::new(
                    StateObjectKindId::new(ACTOR_OBJECT_KIND),
                    proposal.actor.raw(),
                    StatePropertyId::new(ACTOR_BODY_PROPERTY),
                ),
                actor_state_fingerprint(actor),
                actor_state_fingerprint(&proposal.next_actor),
            )?,
            CausalEffect::new(
                CausalTarget::new(
                    StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND),
                    material_surface_object_id(proposal.surface),
                    StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY),
                ),
                material_surface_fingerprint(proposal.before_surface),
                material_surface_fingerprint(proposal.after_surface),
            )?,
        ],
    )?;
    let trace = state
        .traces
        .commit_batch(time, Phase::Action, vec![event])?[0];
    state.insert_material_surface(
        proposal.surface,
        MaterialSurface {
            last_transition: trace,
            last_contact_trace: Some(trace),
            ..proposal.after_surface
        },
    );
    state.insert_pending_material_surface_change(proposal.surface);
    record_material_surface_transition(
        state,
        MaterialSurfaceTransition {
            id: proposal.surface,
            occurred_at: time,
            before_condition: proposal.before_surface.condition,
            after_condition: proposal.after_surface.condition,
            mana_total: 0,
            contact_trace: Some(trace),
            mana_effect_trace: None,
            transition_trace: trace,
        },
    );
    Ok(trace)
}

pub(crate) fn commit_mana_material_surface_effect_events(
    state: &mut RuntimeState,
    time: SimulationTime,
    proposals: &[LocalManaMaterialSurfaceProposal],
) -> Result<Vec<TraceId>, RuntimeError> {
    let events = proposals
        .iter()
        .map(|proposal| {
            let mut effects = vec![CausalEffect::new(
                CausalTarget::new(
                    StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND),
                    material_surface_object_id(proposal.surface),
                    StatePropertyId::new(MATERIAL_SURFACE_MANA_GATE_PROPERTY),
                ),
                material_surface_gate_fingerprint(proposal.before.gate.active),
                material_surface_gate_fingerprint(proposal.after_active),
            )?];
            if let Some(after_condition) = proposal.after_condition {
                let mut after = proposal.before;
                after.condition = after_condition;
                effects.push(CausalEffect::new(
                    CausalTarget::new(
                        StateObjectKindId::new(MATERIAL_SURFACE_OBJECT_KIND),
                        material_surface_object_id(proposal.surface),
                        StatePropertyId::new(MATERIAL_SURFACE_CONDITION_PROPERTY),
                    ),
                    material_surface_fingerprint(proposal.before),
                    material_surface_fingerprint(after),
                )?);
            }
            effects.sort_unstable_by_key(|effect| effect.target());
            CausalEventProposal::new(
                proposal.key,
                EventKindId::new(MATERIAL_SURFACE_MANA_EVENT_KIND),
                proposal.causes.clone(),
                effects,
            )
            .map_err(RuntimeError::from)
        })
        .collect::<Result<Vec<_>, _>>()?;
    state.traces.commit_batch(time, Phase::Mana, events)
}

pub(crate) fn apply_local_mana_material_surface_transition(
    state: &mut RuntimeState,
    time: SimulationTime,
    proposal: &LocalManaMaterialSurfaceProposal,
    trace: TraceId,
) {
    let mut after = proposal.before;
    after.gate.active = proposal.after_active;
    after.gate.last_transition = Some(trace);
    if let Some(condition) = proposal.after_condition {
        after.condition = condition;
        after.last_transition = trace;
        state.insert_pending_material_surface_change(proposal.surface);
        record_material_surface_transition(
            state,
            MaterialSurfaceTransition {
                id: proposal.surface,
                occurred_at: time,
                before_condition: proposal.before.condition,
                after_condition: condition,
                mana_total: state.mana.total_intensity(),
                contact_trace: proposal.contact_trace,
                mana_effect_trace: Some(trace),
                transition_trace: trace,
            },
        );
    }
    state.insert_material_surface(proposal.surface, after);
    record_material_surface_gate_transition(
        state,
        MaterialSurfaceGateTransition {
            id: proposal.surface,
            occurred_at: time,
            before_active: proposal.before.gate.active,
            after_active: proposal.after_active,
            local_mana_before: proposal.local_mana_before,
            local_mana_after: proposal.local_mana_after,
            local_mana_trace: proposal.local_mana_trace,
            contact_trace: proposal.contact_trace,
            transition_trace: trace,
        },
    );
}

/// Appends to a window of surface changes. A full one first drops its oldest
/// expendable entry, or its oldest. Answers what it dropped and from where.
pub(crate) fn push_into_window<T>(
    window: &mut Vec<T>,
    entry: T,
    expendable: impl Fn(&T) -> bool,
) -> Option<(usize, T)> {
    let evicted = (window.len() == MAX_MATERIAL_SURFACE_TRANSITIONS).then(|| {
        let index = window.iter().position(expendable).unwrap_or(0);
        (index, window.remove(index))
    });
    window.push(entry);
    evicted
}

/// A change no mana took part in.
pub(crate) fn expendable_transition(transition: &MaterialSurfaceTransition) -> bool {
    transition.mana_effect_trace.is_none()
}

/// A gate that closed.
pub(crate) fn expendable_gate_transition(transition: &MaterialSurfaceGateTransition) -> bool {
    !transition.after_active
}

pub(crate) fn record_material_surface_transition(
    state: &mut RuntimeState,
    transition: MaterialSurfaceTransition,
) {
    if let Err(error) = stage_material_surface_transition_evidence(state, &transition) {
        state.failure.get_or_insert(error);
        return;
    }
    let evicted = push_into_window(
        &mut state.material_surface_transitions,
        transition,
        expendable_transition,
    );
    state.tick_undo.push_undo(move |state| {
        let _ = state.material_surface_transitions.pop();
        if let Some((index, transition)) = evicted {
            state.material_surface_transitions.insert(index, transition);
        }
    });
}

fn record_material_surface_gate_transition(
    state: &mut RuntimeState,
    transition: MaterialSurfaceGateTransition,
) {
    if let Err(error) = stage_material_surface_gate_evidence(state, &transition) {
        state.failure.get_or_insert(error);
        return;
    }
    let evicted = push_into_window(
        &mut state.material_surface_gate_transitions,
        transition,
        expendable_gate_transition,
    );
    state.tick_undo.push_undo(move |state| {
        let _ = state.material_surface_gate_transitions.pop();
        if let Some((index, transition)) = evicted {
            state
                .material_surface_gate_transitions
                .insert(index, transition);
        }
    });
}

pub(crate) fn record_material_surface_thermal_transition(
    state: &mut RuntimeState,
    transition: MaterialSurfaceThermalTransition,
) {
    if let Err(error) = stage_material_surface_thermal_evidence(state, &transition) {
        state.failure.get_or_insert(error);
        return;
    }
    let evicted = push_into_window(
        &mut state.material_surface_thermal_transitions,
        transition,
        |_| true,
    );
    state.tick_undo.push_undo(move |state| {
        let _ = state.material_surface_thermal_transitions.pop();
        if let Some((index, transition)) = evicted {
            state
                .material_surface_thermal_transitions
                .insert(index, transition);
        }
    });
}

fn stage_material_surface_transition_evidence(
    state: &mut RuntimeState,
    transition: &MaterialSurfaceTransition,
) -> Result<(), RuntimeError> {
    let mut payload = Vec::new();
    encode_material_surface_id(&mut payload, transition.id);
    payload.extend_from_slice(&transition.occurred_at.raw().to_le_bytes());
    payload.extend_from_slice(&transition.before_condition.to_le_bytes());
    payload.extend_from_slice(&transition.after_condition.to_le_bytes());
    payload.extend_from_slice(&transition.mana_total.to_le_bytes());
    encode_optional_material_trace(&mut payload, transition.contact_trace);
    encode_optional_material_trace(&mut payload, transition.mana_effect_trace);
    payload.extend_from_slice(&transition.transition_trace.raw().to_le_bytes());
    let mut key = Vec::with_capacity(24);
    encode_material_surface_id(&mut key, transition.id);
    key.extend_from_slice(&transition.transition_trace.raw().to_le_bytes());
    stage_material_surface_evidence(
        state,
        MATERIAL_SURFACE_TRANSITION_EVIDENCE_SCHEMA,
        transition.occurred_at,
        transition.transition_trace,
        key,
        payload,
    )
}

fn stage_material_surface_gate_evidence(
    state: &mut RuntimeState,
    transition: &MaterialSurfaceGateTransition,
) -> Result<(), RuntimeError> {
    let mut payload = Vec::new();
    encode_material_surface_id(&mut payload, transition.id);
    payload.extend_from_slice(&transition.occurred_at.raw().to_le_bytes());
    payload.push(u8::from(transition.before_active));
    payload.push(u8::from(transition.after_active));
    payload.extend_from_slice(&transition.local_mana_before.to_le_bytes());
    payload.extend_from_slice(&transition.local_mana_after.to_le_bytes());
    payload.extend_from_slice(&transition.local_mana_trace.raw().to_le_bytes());
    encode_optional_material_trace(&mut payload, transition.contact_trace);
    payload.extend_from_slice(&transition.transition_trace.raw().to_le_bytes());
    let mut key = Vec::with_capacity(24);
    encode_material_surface_id(&mut key, transition.id);
    key.extend_from_slice(&transition.transition_trace.raw().to_le_bytes());
    stage_material_surface_evidence(
        state,
        MATERIAL_SURFACE_GATE_EVIDENCE_SCHEMA,
        transition.occurred_at,
        transition.transition_trace,
        key,
        payload,
    )
}

fn stage_material_surface_thermal_evidence(
    state: &mut RuntimeState,
    transition: &MaterialSurfaceThermalTransition,
) -> Result<(), RuntimeError> {
    let mut payload = Vec::new();
    encode_material_surface_id(&mut payload, transition.id);
    payload.extend_from_slice(&transition.occurred_at.raw().to_le_bytes());
    payload.extend_from_slice(&transition.before_retained.to_le_bytes());
    payload.extend_from_slice(&transition.after_retained.to_le_bytes());
    payload.extend_from_slice(&transition.cell_pre_state.to_le_bytes());
    payload.extend_from_slice(&transition.signed_flux.to_le_bytes());
    payload.extend_from_slice(&transition.cell_trace.raw().to_le_bytes());
    payload.extend_from_slice(&transition.transition_trace.raw().to_le_bytes());
    let mut key = Vec::with_capacity(24);
    encode_material_surface_id(&mut key, transition.id);
    key.extend_from_slice(&transition.transition_trace.raw().to_le_bytes());
    stage_material_surface_evidence(
        state,
        MATERIAL_SURFACE_THERMAL_EVIDENCE_SCHEMA,
        transition.occurred_at,
        transition.transition_trace,
        key,
        payload,
    )
}

fn stage_material_surface_evidence(
    state: &mut RuntimeState,
    schema: EvidenceSchemaId,
    time: SimulationTime,
    transition_trace: TraceId,
    key: Vec<u8>,
    payload: Vec<u8>,
) -> Result<(), RuntimeError> {
    if state.tick_history.is_none() {
        return Ok(());
    }
    let event = state
        .traces
        .event(transition_trace)?
        .ok_or(RuntimeError::InvalidSnapshot(
            "unknown material evidence trace",
        ))?;
    let mut anchors = event.causes().to_vec();
    anchors.push(transition_trace);
    anchors.sort_unstable();
    anchors.dedup();
    causafera_core::cost_profile::hashed(payload.len() as u64);
    let payload_digest = StateFingerprint::new(*blake3::hash(&payload).as_bytes());
    let record = DomainEvidenceRecord::new(
        transition_trace.raw(),
        schema,
        MATERIAL_SURFACE_EVIDENCE_VERSION,
        Criticality::ExplanationOnly,
        time,
        anchors,
        key,
        payload,
        payload_digest,
    )?;
    state.stage_history_evidence(std::slice::from_ref(&record))
}

fn encode_material_surface_id(output: &mut Vec<u8>, id: MaterialSurfaceId) {
    output.extend_from_slice(&id.chunk.chart.raw().to_le_bytes());
    output.extend_from_slice(&id.chunk.chunk.x.to_le_bytes());
    output.extend_from_slice(&id.chunk.chunk.y.to_le_bytes());
    output.extend_from_slice(&id.chunk.chunk.z.to_le_bytes());
    output.extend_from_slice(&id.cell_index.to_le_bytes());
}

fn encode_optional_material_trace(output: &mut Vec<u8>, trace: Option<TraceId>) {
    match trace {
        Some(trace) => {
            output.push(1);
            output.extend_from_slice(&trace.raw().to_le_bytes());
        }
        None => output.push(0),
    }
}

pub(crate) fn resolve_material_surface(
    state: &RuntimeState,
    position: WorldCoord,
) -> Option<MaterialSurfaceId> {
    state.material_surfaces.keys().copied().min_by_key(|id| {
        let surface_position = WorldCoord::new(
            i64::from(id.chunk.chunk.x),
            i64::from(id.chunk.chunk.y),
            i64::from(id.chunk.chunk.z),
        );
        (
            position.x.abs_diff(surface_position.x)
                + position.y.abs_diff(surface_position.y)
                + position.z.abs_diff(surface_position.z),
            *id,
        )
    })
}

pub(crate) fn material_surface_physical_signals(
    state: &RuntimeState,
    time: SimulationTime,
) -> Vec<PhysicalSignal> {
    const MATERIAL_SURFACE_SIGNAL_GAIN: i64 = 16;
    if !state.config.material_surface_signals_enabled {
        return Vec::new();
    }
    state
        .material_surfaces
        .iter()
        .filter(|(_, surface)| surface.contact_count > 0)
        .map(|(id, surface)| {
            PhysicalSignal::new(
                EntityId::new(material_surface_object_id(*id)),
                SignalChannelId::new(
                    SensorKindId::new(1)
                        .raw()
                        .saturating_add(ACTOR_SIGNAL_CHANNEL),
                ),
                WorldCoord::new(
                    i64::from(id.chunk.chunk.x),
                    i64::from(id.chunk.chunk.y),
                    i64::from(id.chunk.chunk.z),
                ),
                SignalMagnitude::new(
                    surface
                        .condition
                        .saturating_mul(MATERIAL_SURFACE_SIGNAL_GAIN),
                ),
                time,
                surface.last_transition,
            )
        })
        .collect()
}

pub(crate) fn cell_object_id(chunk: ChartChunkCoord, cell_index: u16) -> u64 {
    chart_chunk_hash(chunk) ^ u64::from(cell_index)
}
