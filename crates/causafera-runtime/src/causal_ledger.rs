//! Where the runtime's events go.
//!
//! A V9 session keeps every event in its trace store, and the store's identifiers
//! are the causal identity. A V10 session ([`CausalLedger::enter_continuation`])
//! names events by [`EventAddressV1`] instead and holds them as handles in a
//! [`CausalHandleTable`]. With [`AuditTap::None`] nothing is added to the store
//! after genesis; with [`AuditTap::Full`] every record is also stored, under the
//! identifier equal to its handle.
//!
//! An address is derived when the event is committed, from the proposal alone:
//! its producer and operation, its substage, its subject and how many events of
//! the same four came before it in the tick. Both taps derive it the same way.
//! See `docs/rfc/RFC-PERSIST-003.md`, "Event addresses".

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use causafera_core::{
    CausalCommitError, CausalDagBatchLimits, CausalEffect, CausalEventDagCause,
    CausalEventDagProposal, CausalEventProposal, CausalEventProposalKey, CausalHandleTable,
    CausalTraceStore, EventAddressV1, Phase, SubjectRegistry,
};
use causafera_domains::{HydrologyTransferReceipt, HydrologyWorkers};
use causafera_geography::{HydrologyCarrierKey, HydrologyCellKey};
use causafera_types::{EventKindId, SimulationTime, TraceId};

use crate::event_order::{
    DERIVED_EVENT_KINDS, GENESIS_PRODUCER_ID, HYDROLOGY_PRODUCER_ID, LEGACY_PRODUCER_ID,
    v10_producer_of,
};
use crate::pattern_history::trace_descends_from;
use crate::{RuntimeError, RuntimeState};

mod dense_key;
mod evidence;
mod scope_hasher;
mod witness;
pub(crate) use dense_key::DenseKey;
pub use evidence::{
    HydrologyTransferEvidence, MaterialContactEvidence, MaterialExchangeEvidence,
    MaterialGateEvidence, ThermalReservoirEvidence, ThermalTransferEvidence, TickEvidence,
};
pub use witness::Witness;

/// The namespace of the registry that numbers hydrology's carriers.
const HYDROLOGY_SUBJECT_NAMESPACE: u32 = HYDROLOGY_PRODUCER_ID;

/// Sets apart the addresses of V9 aggregation events in the table.
const DERIVED_OPERATION: u32 = 0x8000_0000;

/// Which witnesses a V10 execution keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditTap {
    /// Only addresses. Events carry no record.
    None,
    /// Every record, as V9 writes it.
    Full,
}

/// Producer, operation, substage and subject: what an ordinal counts within.
type OrdinalScope = (u32, u32, u16, u64);

#[derive(Clone, Debug)]
struct Continuation {
    tap: AuditTap,
    /// Set for one witnessed tick of an unaudited session.
    capture: Option<witness::Capture>,
    table: CausalHandleTable,
    subjects: SubjectRegistry,
    ordinal_tick: u64,
    /// Looked up and cleared, never iterated. Clearing keeps its memory, so a
    /// tick allocates nothing for the scopes it names.
    ordinals: HashMap<OrdinalScope, u32, scope_hasher::ScopeHashing>,
    /// The tick a hydrology address was last counted in `ordinals`.
    mapped_hydrology_tick: Option<u64>,
    /// The tick a dense hydrology batch was last committed in. Such a batch
    /// numbers its events without `ordinals`, so it is the only issuer of
    /// hydrology addresses in its tick.
    dense_hydrology_tick: Option<u64>,
    /// The table size at which unnamed handles are next collected.
    collect_above: usize,
    /// Handles a collection keeps whether or not anything names them: those of
    /// view windows set aside while a tick is observed.
    pinned: Vec<TraceId>,
}

/// Handles a table may hold beyond [`COLLECT_GROWTH`] times what was named at
/// the last collection, so that a small world is not collected every tick.
const COLLECT_SLACK: usize = 1 << 16;
/// Keeps the cost of a collection proportional to the events between two, and
/// the table small enough for the memory a cell may cost (plan D55).
const COLLECT_GROWTH: usize = 3;

impl Continuation {
    fn address(
        &mut self,
        tick: u64,
        producer: u32,
        operation: u32,
        substage: u16,
        subject: u64,
    ) -> Result<EventAddressV1, RuntimeError> {
        if tick != self.ordinal_tick {
            self.ordinal_tick = tick;
            self.ordinals.clear();
        }
        let next = self
            .ordinals
            .entry((producer, operation, substage, subject))
            .or_insert(0);
        let address = EventAddressV1 {
            completed_tick: tick,
            stable_producer_id: producer,
            operation_schema_id: operation,
            stable_subject_id: subject,
            operation_ordinal: *next,
            substage,
        };
        *next = next
            .checked_add(1)
            .ok_or(CausalCommitError::IdentifierExhausted)?;
        Ok(address)
    }

    /// The address of an event of `kind` committed outside a hydrology batch.
    fn event_address(
        &mut self,
        time: SimulationTime,
        kind: EventKindId,
    ) -> Result<EventAddressV1, RuntimeError> {
        let (producer, operation) = event_scope(time, kind)?;
        self.address(time.raw(), producer, operation, 0, 0)
    }

    /// `derived` marks a V9 aggregation event, which is no V10 operation: it
    /// counts apart, so that omitting it moves no other event's ordinal.
    fn hydrology_address(
        &mut self,
        time: SimulationTime,
        (substage, process_kind, carrier_key): (u8, u32, &[u8]),
        derived: bool,
    ) -> Result<EventAddressV1, RuntimeError> {
        if self.dense_hydrology_tick == Some(time.raw()) {
            return Err(SECOND_HYDROLOGY_ISSUER);
        }
        self.mapped_hydrology_tick = Some(time.raw());
        let subject = self.subjects.id(carrier_key).unwrap_or(0);
        self.subject_address(time, (substage, process_kind, subject), derived)
    }

    /// [`Self::hydrology_address`] once the carrier's number is known.
    fn subject_address(
        &mut self,
        time: SimulationTime,
        (substage, process_kind, subject): (u8, u32, u64),
        derived: bool,
    ) -> Result<EventAddressV1, RuntimeError> {
        let operation = if derived {
            DERIVED_OPERATION | process_kind
        } else {
            process_kind
        };
        self.address(
            time.raw(),
            HYDROLOGY_PRODUCER_ID,
            operation,
            u16::from(substage),
            subject,
        )
    }
}

const SECOND_HYDROLOGY_ISSUER: RuntimeError =
    RuntimeError::InvalidSnapshot("a dense hydrology batch is the only one of its tick");

fn event_scope(time: SimulationTime, kind: EventKindId) -> Result<(u32, u32), RuntimeError> {
    let operation = u32::try_from(kind.raw())
        .map_err(|_| RuntimeError::UnaddressedEvent { kind: kind.raw() })?;
    let producer = if time.raw() == 0 {
        GENESIS_PRODUCER_ID
    } else {
        v10_producer_of(operation).ok_or(RuntimeError::UnaddressedEvent { kind: kind.raw() })?
    };
    Ok((producer, operation))
}

#[derive(Debug)]
pub(crate) struct CausalLedger {
    store: CausalTraceStore,
    continuation: Option<Box<Continuation>>,
}

/// Reads pass to the record store. Writes go through the methods below, so no
/// event can be committed past the handle table.
impl std::ops::Deref for CausalLedger {
    type Target = CausalTraceStore;

    fn deref(&self) -> &CausalTraceStore {
        &self.store
    }
}

impl CausalLedger {
    pub(crate) fn new(store: CausalTraceStore) -> Self {
        Self {
            store,
            continuation: None,
        }
    }

    /// The record store for writes that are not ticks: restoring and trimming.
    /// In a V10 session without audit the store holds genesis only, so a tick
    /// that reads it for a later event finds nothing.
    pub(crate) fn store_mut(&mut self) -> &mut CausalTraceStore {
        &mut self.store
    }

    pub(crate) fn is_continuation(&self) -> bool {
        self.continuation.is_some()
    }

    /// Whether this is a V10 execution that stores every record.
    pub(crate) fn is_audited_continuation(&self) -> bool {
        self.continuation
            .as_ref()
            .is_some_and(|state| state.tap == AuditTap::Full)
    }

    /// Whether this ledger's trace IDs may enter a forcing fingerprint: a V10
    /// handle is renumbered by every resume.
    pub(crate) fn forcing_origin_identity(&self) -> causafera_domains::ForcingOriginIdentity {
        if self.is_continuation() {
            causafera_domains::ForcingOriginIdentity::Record
        } else {
            causafera_domains::ForcingOriginIdentity::Trace
        }
    }

    /// The handle table of a V10 session.
    pub(crate) fn table(&self) -> Option<&CausalHandleTable> {
        self.continuation.as_ref().map(|state| &state.table)
    }

    /// Makes an imported session an unaudited V10 one over `table`.
    pub(crate) fn resume_continuation(
        &mut self,
        table: CausalHandleTable,
        hydrology_carriers: Vec<Vec<u8>>,
    ) -> Result<(), RuntimeError> {
        if self.continuation.is_some() {
            return Err(RuntimeError::InvalidSnapshot(
                "the session already runs the V10 ledger",
            ));
        }
        self.continuation = Some(Box::new(Continuation::new(
            AuditTap::None,
            table,
            hydrology_carriers,
        )?));
        Ok(())
    }

    /// The address a V10 handle stands for.
    pub(crate) fn address(&self, handle: TraceId) -> Option<EventAddressV1> {
        self.continuation.as_ref()?.table.address(handle)
    }

    /// The identifier the next committed event will take.
    pub(crate) fn next_trace_id(&self) -> u64 {
        self.continuation.as_ref().map_or_else(
            || self.store.next_trace_id(),
            |state| state.table.next_handle(),
        )
    }

    /// Turns a freshly bootstrapped store into a V10 session: genesis records get
    /// their addresses and handles, and hydrology's anchoring carriers their
    /// subject numbers.
    pub(crate) fn enter_continuation(
        &mut self,
        tap: AuditTap,
        hydrology_carriers: Vec<Vec<u8>>,
        anchor: Option<TraceId>,
    ) -> Result<(), RuntimeError> {
        if self.continuation.is_some() {
            return Err(RuntimeError::InvalidSnapshot(
                "the session already runs the V10 ledger",
            ));
        }
        let mut state = Continuation::new(tap, CausalHandleTable::new(), hydrology_carriers)?;
        for raw in 0..self.store.next_trace_id() {
            let event =
                self.store
                    .event(TraceId::new(raw))?
                    .ok_or(RuntimeError::InvalidSnapshot(
                        "genesis history is incomplete",
                    ))?;
            let address = state.event_address(event.time(), event.kind())?;
            let handle = state.table.commit(address, event.causes())?;
            if anchor == Some(handle) {
                state.table.move_anchor(handle)?;
            }
        }
        if tap == AuditTap::Full {
            // Nothing publishes and trims a V10 session's records, so the audit
            // holds them all. Bounding it belongs to replay (plan P5).
            self.store.set_hot_budget(usize::MAX);
        }
        self.continuation = Some(Box::new(state));
        Ok(())
    }

    /// The table a V9 state's references resolve in once it goes on as V10.
    /// Each keeps its number, so the state is carried over unchanged, and is
    /// addressed by what the V9 history records of it.
    pub(crate) fn legacy_table(
        &self,
        mut named: Vec<TraceId>,
        anchor: Option<TraceId>,
    ) -> Result<CausalHandleTable, RuntimeError> {
        named.extend(anchor);
        named.sort_unstable();
        named.dedup();
        let record = |trace| {
            self.store
                .event(trace)?
                .ok_or(RuntimeError::InvalidSnapshot(
                    "the legacy history lacks an event the state names",
                ))
        };
        // Whether each visited event descends from the anchor. Shared by every
        // name, so no part of the history is walked twice.
        let mut descends = BTreeMap::<TraceId, bool>::new();
        let mut entries = Vec::with_capacity(named.len());
        for trace in named {
            let mut pending = vec![trace];
            while let Some(&candidate) = pending.last() {
                let answer = match anchor {
                    _ if descends.contains_key(&candidate) => None,
                    Some(anchor) if candidate > anchor => {
                        let causes = record(candidate)?.causes().to_vec();
                        let unknown = causes
                            .iter()
                            .copied()
                            .filter(|cause| !descends.contains_key(cause))
                            .collect::<Vec<_>>();
                        if !unknown.is_empty() {
                            pending.extend(unknown);
                            continue;
                        }
                        Some(causes.iter().any(|cause| descends[cause]))
                    }
                    // Nothing committed before an event can descend from it.
                    anchor => Some(anchor == Some(candidate)),
                };
                if let Some(answer) = answer {
                    descends.insert(candidate, answer);
                }
                pending.pop();
            }
            let event = record(trace)?;
            let kind = event.kind().raw();
            let address = EventAddressV1 {
                completed_tick: event.time().raw(),
                stable_producer_id: LEGACY_PRODUCER_ID,
                operation_schema_id: u32::try_from(kind)
                    .map_err(|_| RuntimeError::UnaddressedEvent { kind })?,
                stable_subject_id: trace.raw(),
                operation_ordinal: 0,
                substage: 0,
            };
            entries.push((trace, address, descends[&trace]));
        }
        Ok(CausalHandleTable::restore_sparse(
            entries,
            self.store.next_trace_id(),
            anchor,
        )?)
    }

    /// Whether ticks may skip building witnesses.
    pub(crate) fn unaudited(&self) -> bool {
        self.continuation
            .as_ref()
            .is_some_and(|state| state.tap == AuditTap::None && state.capture.is_none())
    }

    /// Makes the ticks until [`Self::take_witnesses`] build witnesses.
    pub(crate) fn capture_witnesses(&mut self) -> Result<(), RuntimeError> {
        let Some(state) = self
            .continuation
            .as_mut()
            .filter(|state| state.tap == AuditTap::None)
        else {
            return Err(RuntimeError::InvalidSnapshot(
                "only an unaudited V10 session witnesses a tick on request",
            ));
        };
        state.capture = Some(witness::Capture::default());
        Ok(())
    }

    pub(crate) fn take_witnesses(&mut self) -> (Vec<Witness>, TickEvidence) {
        self.continuation
            .as_mut()
            .and_then(|state| state.capture.take())
            .map_or_else(Default::default, witness::Capture::finish)
    }

    /// Notes which of `committed` moved each receipt's water, if a witnessed
    /// tick is open.
    pub(crate) fn note_transfer_events(
        &mut self,
        receipts: &[HydrologyTransferReceipt],
        committed: &BTreeMap<CausalEventProposalKey, TraceId>,
    ) -> Result<(), RuntimeError> {
        if let Some(capture) = self
            .continuation
            .as_mut()
            .and_then(|state| state.capture.as_mut())
        {
            capture.transfer_events =
                evidence::transfer_events(receipts, |key| committed.get(key).copied())?;
        }
        Ok(())
    }

    /// Commits events of a numeric tick, which have no parent lists, in the
    /// order a witnessed tick would number them. Only an unaudited session may.
    pub(crate) fn commit_dense(
        &mut self,
        time: SimulationTime,
        kinds: impl IntoIterator<Item = u64>,
    ) -> Result<Vec<TraceId>, RuntimeError> {
        let Some(state) = self
            .continuation
            .as_mut()
            .filter(|state| state.tap == AuditTap::None)
        else {
            return Err(RuntimeError::InvalidSnapshot(
                "only an unaudited session commits events without parents",
            ));
        };
        kinds
            .into_iter()
            .map(|kind| {
                let address = state.event_address(time, EventKindId::new(kind))?;
                Ok(state.table.commit(address, &[])?)
            })
            .collect()
    }

    /// Commits the events a numeric hydrology tick anchors values to, without
    /// parents. Only an unaudited session may.
    ///
    /// Handles are issued in key order, while a witnessed batch issues them
    /// parents first. So the two taps number these events differently and only
    /// their addresses agree. Nothing authoritative may order by a handle across
    /// a causal batch: handle order means something only inside a flat batch,
    /// where it is proposal-key order in every mode.
    ///
    /// `keys` must be strictly ascending; the handles come back in that order.
    pub(crate) fn commit_hydrology_dense<'a>(
        &mut self,
        time: SimulationTime,
        keys: impl IntoIterator<Item = &'a DenseKey>,
        workers: &HydrologyWorkers,
    ) -> Result<Vec<TraceId>, RuntimeError> {
        let Some(state) = self
            .continuation
            .as_mut()
            .filter(|state| state.tap == AuditTap::None)
        else {
            return Err(RuntimeError::InvalidSnapshot(
                "only an unaudited session commits events without parents",
            ));
        };
        let tick = Some(time.raw());
        if state.dense_hydrology_tick == tick || state.mapped_hydrology_tick == tick {
            return Err(SECOND_HYDROLOGY_ISSUER);
        }
        state.dense_hydrology_tick = tick;
        let keys: Vec<&DenseKey> = keys.into_iter().collect();
        // The keys ascend, so their carriers ascend in long runs.
        let parts: Vec<&[&DenseKey]> = keys.chunks(workers.part()).collect();
        let registry = &state.subjects;
        let subjects = workers.map(&parts, |_, part| {
            let mut walk = registry.walk();
            Ok::<Vec<u64>, RuntimeError>(
                part.iter()
                    .map(|key| walk.id(key.carrier_key()).unwrap_or(0))
                    .collect(),
            )
        })?;
        // Keys that differ only in their local ordinal are adjacent and share
        // a scope; a named carrier shares it with no other key.
        let mut previous: Option<&DenseKey> = None;
        let mut ordinal = 0;
        keys.into_iter()
            .zip(subjects.into_iter().flatten())
            .map(|(key, subject)| {
                let same = previous
                    .replace(key)
                    .is_some_and(|held| held.same_operation(key));
                ordinal = if same { ordinal + 1 } else { 0 };
                let address = if subject == 0 {
                    // Carriers without a number share one subject, and their
                    // keys need not be adjacent.
                    let named = (key.substage(), key.process_kind(), subject);
                    state.subject_address(time, named, false)?
                } else {
                    EventAddressV1 {
                        completed_tick: time.raw(),
                        stable_producer_id: HYDROLOGY_PRODUCER_ID,
                        operation_schema_id: key.process_kind(),
                        stable_subject_id: subject,
                        operation_ordinal: ordinal,
                        substage: u16::from(key.substage()),
                    }
                };
                Ok(state.table.commit(address, &[])?)
            })
            .collect()
    }

    /// Commits events whose causes are all already committed, and returns their
    /// identifiers in proposal-key order.
    pub(crate) fn commit_batch(
        &mut self,
        time: SimulationTime,
        phase: Phase,
        mut events: Vec<CausalEventProposal>,
    ) -> Result<Vec<TraceId>, RuntimeError> {
        let Some(state) = self.continuation.as_mut() else {
            return Ok(self.store.commit_batch(time, phase, events)?);
        };
        events.sort_by_key(CausalEventProposal::key);
        if let Some(pair) = events
            .windows(2)
            .find(|pair| pair[0].key() == pair[1].key())
        {
            return Err(CausalCommitError::DuplicateProposalKey { key: pair[0].key() }.into());
        }
        let addressed = events
            .iter()
            .map(|event| {
                Ok((
                    state.event_address(time, event.kind())?,
                    event.causes().to_vec(),
                ))
            })
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        let witnessed = state.capture.is_some().then(|| {
            events
                .iter()
                .map(|event| witness::Recorded {
                    phase,
                    kind: event.kind(),
                    causes: event.causes().to_vec(),
                    effects: event.effects().to_vec(),
                })
                .collect::<Vec<_>>()
        });
        let recorded = match state.tap {
            AuditTap::Full => Some(self.store.commit_batch(time, phase, events)?),
            AuditTap::None => None,
        };
        let handles = addressed
            .into_iter()
            .map(|(address, causes)| state.table.commit(address, &causes))
            .collect::<Result<Vec<_>, _>>()?;
        if let (Some(capture), Some(witnessed)) = (&mut state.capture, witnessed) {
            for (handle, event) in handles.iter().zip(witnessed) {
                capture.record(&state.table, *handle, event)?;
            }
        }
        if recorded.is_some_and(|recorded| recorded != handles) {
            return Err(RuntimeError::InvalidSnapshot(
                "records and handles were numbered differently",
            ));
        }
        Ok(handles)
    }

    /// Commits a hydrology batch, whose events may cause one another.
    ///
    /// Handles are issued in the order the store issues identifiers: always the
    /// least ready key first.
    pub(crate) fn commit_dag(
        &mut self,
        time: SimulationTime,
        phase: Phase,
        events: Vec<CausalEventDagProposal>,
        limits: CausalDagBatchLimits,
    ) -> Result<BTreeMap<CausalEventProposalKey, TraceId>, RuntimeError> {
        let Some(state) = self.continuation.as_mut() else {
            return Ok(self
                .store
                .commit_dag_batch_for_transaction(time, phase, events, limits)?);
        };
        let mut ordered = events.iter().collect::<Vec<_>>();
        ordered.sort_by(|left, right| left.key().cmp(right.key()));
        let mut pending = BTreeMap::new();
        for event in ordered {
            let derived = DERIVED_EVENT_KINDS.contains(&event.kind().raw());
            let key = event.key();
            let named = (
                key.substage_ordinal(),
                key.process_kind(),
                key.carrier_key(),
            );
            let address = state.hydrology_address(time, named, derived)?;
            if pending
                .insert(event.key().clone(), (address, event.causes().to_vec()))
                .is_some()
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "a batch names one event twice",
                ));
            }
        }
        let witnessed = state.capture.is_some().then(|| {
            events
                .iter()
                .map(|event| {
                    (
                        event.key().clone(),
                        event.kind(),
                        event.causes().to_vec(),
                        event.effects().to_vec(),
                    )
                })
                .collect::<Vec<_>>()
        });
        let recorded = match state.tap {
            AuditTap::Full => Some(
                self.store
                    .commit_dag_batch_for_transaction(time, phase, events, limits)?,
            ),
            AuditTap::None => None,
        };
        let handles = commit_in_key_order(&mut state.table, pending)?;
        if let (Some(capture), Some(witnessed)) = (&mut state.capture, witnessed) {
            record_dag(capture, &state.table, phase, &handles, witnessed)?;
        }
        if recorded.is_some_and(|recorded| recorded != handles) {
            return Err(RuntimeError::InvalidSnapshot(
                "records and handles were numbered differently",
            ));
        }
        Ok(handles)
    }

    /// Whether an unaudited session holds enough handles to be worth
    /// collecting. An audited one retains every record anyway.
    pub(crate) fn handles_overgrown(&self) -> bool {
        self.continuation.as_ref().is_some_and(|state| {
            state.tap == AuditTap::None && state.table.len() > state.collect_above
        })
    }

    /// Keeps the handles in `named` and the anchor. Refused inside a tick, and
    /// when a named handle is not held.
    pub(crate) fn retain_handles(&mut self, mut named: Vec<TraceId>) -> Result<(), RuntimeError> {
        let Some(state) = self.continuation.as_mut() else {
            return Err(RuntimeError::InvalidSnapshot(
                "only a V10 session holds handles",
            ));
        };
        named.extend_from_slice(&state.pinned);
        state.table.retain(named)?;
        state.collect_above = state.table.len() * COLLECT_GROWTH + COLLECT_SLACK;
        Ok(())
    }

    /// Replaces the handles a collection keeps beside the named ones.
    pub(crate) fn pin_handles(&mut self, handles: Vec<TraceId>) {
        if let Some(state) = self.continuation.as_mut() {
            state.pinned = handles;
        }
    }

    /// Opens a tick.
    pub(crate) fn begin_tick(&mut self) -> Result<(), RuntimeError> {
        if let Some(state) = self.continuation.as_mut() {
            state.table.begin()?;
        }
        self.store.begin_transaction();
        Ok(())
    }

    pub(crate) fn finish_tick(&mut self) -> Result<(), RuntimeError> {
        self.store.end_transaction()?;
        if let Some(state) = self.continuation.as_mut() {
            state.table.finish()?;
        }
        Ok(())
    }

    pub(crate) fn rollback_tick(&mut self) {
        self.store.rollback_transaction();
        if let Some(state) = self.continuation.as_mut() {
            // A refused tick is retried, so its ordinals start over.
            state.ordinals.clear();
            state.ordinal_tick = 0;
            state.mapped_hydrology_tick = None;
            state.dense_hydrology_tick = None;
            // Only fails with no tick open, and then there is nothing to undo.
            let _ = state.table.rollback();
        }
    }

    /// Records that `anchor` is now the mana anchor.
    pub(crate) fn move_anchor(&mut self, anchor: TraceId) -> Result<(), RuntimeError> {
        if let Some(state) = self.continuation.as_mut() {
            state.table.move_anchor(anchor)?;
        }
        Ok(())
    }

    /// Whether `trace` is the mana anchor `anchor` or descends from it.
    pub(crate) fn descends_from_anchor(&self, trace: TraceId, anchor: TraceId) -> bool {
        match &self.continuation {
            Some(state) => {
                state.table.anchor() == Some(anchor) && state.table.descends_from_anchor(trace)
            }
            None => trace_descends_from(&self.store, trace, anchor),
        }
    }

    /// The address the `index`th event of `kind` will take, counting from the
    /// first of that kind this tick. `None` in a V9 session.
    pub(crate) fn pending_address(
        &self,
        time: SimulationTime,
        kind: EventKindId,
        index: u32,
    ) -> Result<Option<EventAddressV1>, RuntimeError> {
        let Some(state) = &self.continuation else {
            return Ok(None);
        };
        let (producer, operation) = event_scope(time, kind)?;
        let issued = if state.ordinal_tick == time.raw() {
            state
                .ordinals
                .get(&(producer, operation, 0, 0))
                .copied()
                .unwrap_or(0)
        } else {
            0
        };
        Ok(Some(EventAddressV1 {
            completed_tick: time.raw(),
            stable_producer_id: producer,
            operation_schema_id: operation,
            stable_subject_id: 0,
            operation_ordinal: issued
                .checked_add(index)
                .ok_or(CausalCommitError::IdentifierExhausted)?,
            substage: 0,
        }))
    }
}

impl Continuation {
    fn new(
        tap: AuditTap,
        table: CausalHandleTable,
        hydrology_carriers: Vec<Vec<u8>>,
    ) -> Result<Self, RuntimeError> {
        Ok(Self {
            tap,
            capture: None,
            collect_above: COLLECT_SLACK,
            pinned: Vec::new(),
            table,
            subjects: SubjectRegistry::bootstrap(HYDROLOGY_SUBJECT_NAMESPACE, hydrology_carriers)?,
            ordinal_tick: 0,
            ordinals: HashMap::default(),
            mapped_hydrology_tick: None,
            dense_hydrology_tick: None,
        })
    }
}

impl RuntimeState {
    /// Switches a freshly bootstrapped state to the V10 ledger.
    pub(crate) fn enter_continuation(&mut self, tap: AuditTap) -> Result<(), RuntimeError> {
        if self.advanced_through.raw() != 0 {
            return Err(RuntimeError::InvalidSnapshot(
                "only a fresh world can enter the V10 ledger",
            ));
        }
        let carriers = self.hydrology_carriers()?;
        self.traces
            .enter_continuation(tap, carriers, self.latest_mana_trace)
    }

    /// Takes over an imported state as an unaudited V10 session over `table`.
    pub(crate) fn resume_continuation(
        &mut self,
        table: CausalHandleTable,
    ) -> Result<(), RuntimeError> {
        let carriers = self.hydrology_carriers()?;
        self.traces.resume_continuation(table, carriers)
    }

    /// Every carrier a continuation value can be anchored to.
    fn hydrology_carriers(&self) -> Result<Vec<Vec<u8>>, RuntimeError> {
        let mut carriers = Vec::new();
        for (chunk, field) in self.hydrology.fields.fields() {
            carriers.push(HydrologyCarrierKey::ResolutionChunk(*chunk).encode());
            for ordinal in 0..field.cells().len() {
                let ordinal = u16::try_from(ordinal)
                    .map_err(|_| RuntimeError::InvalidSnapshot("a chunk has too many cells"))?;
                let cell = HydrologyCellKey::new(*chunk, ordinal).map_err(|_| {
                    RuntimeError::InvalidSnapshot("a hydrology cell has no carrier key")
                })?;
                carriers.push(HydrologyCarrierKey::Cell(cell).encode());
            }
        }
        carriers.extend(
            self.hydrology
                .conveyance
                .edges()
                .iter()
                .map(|edge| edge.key())
                .map(|edge| HydrologyCarrierKey::Edge(edge).encode()),
        );
        Ok(carriers)
    }
}

/// Commits a batch with local causes in the store's order.
type DagRecord = (
    CausalEventProposalKey,
    EventKindId,
    Vec<CausalEventDagCause>,
    Vec<CausalEffect>,
);

/// Records a committed batch parents first, which is the order its handles were
/// issued in.
fn record_dag(
    capture: &mut witness::Capture,
    table: &CausalHandleTable,
    phase: Phase,
    handles: &BTreeMap<CausalEventProposalKey, TraceId>,
    events: Vec<DagRecord>,
) -> Result<(), RuntimeError> {
    let handle_of = |key: &CausalEventProposalKey| {
        handles
            .get(key)
            .copied()
            .ok_or(RuntimeError::InvalidSnapshot(
                "a batch names an event it does not hold",
            ))
    };
    let mut ordered = events
        .into_iter()
        .map(|(key, kind, causes, effects)| {
            let causes = causes
                .iter()
                .map(|cause| match cause {
                    CausalEventDagCause::Existing(trace) => Ok(*trace),
                    CausalEventDagCause::Local(parent) => handle_of(parent),
                })
                .collect::<Result<Vec<_>, RuntimeError>>()?;
            Ok((
                handle_of(&key)?,
                witness::Recorded {
                    phase,
                    kind,
                    causes,
                    effects,
                },
            ))
        })
        .collect::<Result<Vec<_>, RuntimeError>>()?;
    ordered.sort_by_key(|(handle, _)| handle.raw());
    for (handle, event) in ordered {
        capture.record(table, handle, event)?;
    }
    Ok(())
}

fn commit_in_key_order(
    table: &mut CausalHandleTable,
    pending: BTreeMap<CausalEventProposalKey, (EventAddressV1, Vec<CausalEventDagCause>)>,
) -> Result<BTreeMap<CausalEventProposalKey, TraceId>, RuntimeError> {
    // The map hands the events over in key order, so a position stands for its
    // key and nothing below has to copy or compare one twice.
    let events = pending.into_iter().collect::<Vec<_>>();
    let position = |key: &CausalEventProposalKey| {
        events
            .binary_search_by(|(held, _)| held.cmp(key))
            .map_err(|_| RuntimeError::InvalidSnapshot("a batch names an event it does not hold"))
    };
    let mut waiting = vec![0_usize; events.len()];
    let mut local_parents = Vec::new();
    // One (parent, child) pair for every cause inside the batch.
    let mut links = Vec::new();
    for (child, (_, (_, causes))) in events.iter().enumerate() {
        for cause in causes {
            if let CausalEventDagCause::Local(parent) = cause {
                let parent = position(parent)?;
                local_parents.push(parent);
                links.push((parent, child));
                waiting[child] += 1;
            }
        }
    }
    links.sort_unstable();
    let mut ready = waiting
        .iter()
        .enumerate()
        .filter(|(_, left)| **left == 0)
        .map(|(at, _)| Reverse(at))
        .collect::<BinaryHeap<_>>();
    // Where each event's local parents start, in the order they were listed.
    let starts = waiting
        .iter()
        .scan(0, |end, count| {
            let start = *end;
            *end += count;
            Some(start)
        })
        .collect::<Vec<_>>();
    let mut handles = vec![None; events.len()];
    let mut parents = Vec::new();
    while let Some(Reverse(at)) = ready.pop() {
        let (_, (address, causes)) = &events[at];
        parents.clear();
        let mut local = local_parents[starts[at]..].iter();
        for cause in causes {
            parents.push(match cause {
                CausalEventDagCause::Existing(trace) => *trace,
                CausalEventDagCause::Local(_) => local
                    .next()
                    .and_then(|&parent| handles[parent])
                    .ok_or(RuntimeError::InvalidSnapshot(
                    "a parent was not committed before its child",
                ))?,
            });
        }
        handles[at] = Some(table.commit(*address, &parents)?);
        let first = links.partition_point(|&(parent, _)| parent < at);
        for &(_, child) in links[first..].iter().take_while(|link| link.0 == at) {
            waiting[child] -= 1;
            if waiting[child] == 0 {
                ready.push(Reverse(child));
            }
        }
    }
    events
        .into_iter()
        .zip(handles)
        .map(|((key, _), handle)| {
            handle
                .map(|handle| (key, handle))
                .ok_or(RuntimeError::InvalidSnapshot("a batch is cyclic"))
        })
        .collect()
}

#[cfg(test)]
mod tests;
