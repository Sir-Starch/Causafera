//! V10 continuation pages: what a V10 session keeps and what it resumes from.
//!
//! A page set holds every value a later tick can read and nothing else: no
//! history, evidence or telemetry. Each section is the V9 section of the same
//! state, except that a causal reference is written as an index into a
//! dictionary of event addresses in front of it. So the bytes of a page do not
//! depend on how the run happened to number its handles, and the root over the
//! pages is the continuation identity.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::MutexGuard;

use causafera_core::{CausalHandleTable, CausalTraceSnapshot, EventAddressV1};
use causafera_persistence::{
    LittleEndianEncoder, MAX_PAGE_PAYLOAD, Page, PageKey, PageStore, PageWrite, PersistenceError,
    page_tree_root,
};
use causafera_types::TraceId;

use crate::snapshot_sections::*;
use crate::{HydrologyRuntimeState, Runtime, RuntimeError, RuntimeSnapshotData, RuntimeState};

mod hydrology;
mod kept;
mod references;
mod spatial;
use kept::Keeping;
pub(crate) use kept::KeptDigests;
use references::visit_references;

/// The only page kind so far: a slice of one section.
const SECTION_PAGE_KIND: u16 = 0;
/// One dictionary entry: the address, then its flags.
const ENTRY_LEN: usize = EventAddressV1::ENCODED_LEN + 1;
const DESCENDS_FROM_ANCHOR: u8 = 1;

/// Every section of a page set with its schema version. The experiment manifest
/// is absent when the session has none.
const SECTIONS: &[(u16, u16)] = &[
    (SECTION_RUNTIME_RECIPE, RUNTIME_RECIPE_SECTION_MAJOR),
    (SECTION_SPATIAL_CHUNKS, 1),
    (SECTION_MANA_FIELDS, MANA_SECTION_MAJOR),
    (SECTION_RESOLUTION_FIELD, 1),
    (SECTION_PATTERN_HISTORY, 1),
    (SECTION_PHYSICAL_COUNTERS, PHYSICAL_COUNTERS_SECTION_MAJOR),
    (SECTION_ACTOR_OBJECTIVE, 1),
    (SECTION_ACTOR_SUBJECTIVE, 1),
    (
        SECTION_POPULATION_BOOTSTRAP,
        POPULATION_BOOTSTRAP_SECTION_MAJOR,
    ),
    (SECTION_EXPERIMENT_MANIFEST, 1),
    (MATERIAL_SURFACE_SECTION_ID, MATERIAL_SURFACE_SECTION_MAJOR),
    (
        SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS,
        EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS_SECTION_MAJOR,
    ),
    (THERMAL_SECTION_ID, THERMAL_SECTION_MAJOR),
    // Paged by its own layout.
    (HYDROLOGY_SECTION_ID, hydrology::LAYOUT_VERSION),
];

impl Runtime {
    /// The continuation of a V10 session at its last completed tick.
    pub fn continuation_pages(&self) -> Result<Vec<Page>, RuntimeError> {
        let mut pages = Vec::new();
        self.emit_continuation(&mut |page, _| {
            pages.push(page);
            Ok(())
        })?;
        Ok(pages)
    }

    /// Hands [`Self::continuation_pages`] to `sink` one at a time, holding none.
    pub(crate) fn emit_continuation(&self, sink: &mut PageSink<'_>) -> Result<(), RuntimeError> {
        self.saved_state()?.emit_saved(None, sink)
    }

    /// The state, if it is one a continuation can be made of.
    fn saved_state(&self) -> Result<MutexGuard<'_, RuntimeState>, RuntimeError> {
        let state = self.lock_state()?;
        if let Some(error) = state.failure.clone() {
            return Err(error);
        }
        if state.advanced_through != self.current_time() {
            return Err(RuntimeError::PhaseDesynchronized);
        }
        Ok(state)
    }

    /// The identity of [`Self::continuation_pages`].
    pub fn continuation_root(&self) -> Result<[u8; 32], RuntimeError> {
        let mut digests = BTreeMap::new();
        let mut state = self.saved_state()?;
        let mut kept = std::mem::take(&mut state.kept_digests);
        let mut keeping = Keeping::new(&mut kept);
        let emitted = state.emit_saved(Some(&mut keeping), &mut |page, digest| {
            digests.insert(page.key, digest);
            Ok(())
        });
        let taken = std::mem::take(&mut keeping.taken);
        state.kept_digests = kept;
        emitted?;
        causafera_core::cost_profile::count("continuation.pages_kept", taken.len() as u64);
        digests.extend(taken);
        Ok(page_tree_root(&digests))
    }

    /// Makes the continuation durable under `directory` and returns the root
    /// that names it. Recording which root is current is the caller's.
    pub fn save_continuation(&self, directory: &Path) -> Result<PageWrite, RuntimeError> {
        self.write_continuation(&PageStore::open(directory)?)
    }

    /// As [`Self::save_continuation`], into a store already open.
    pub(crate) fn write_continuation(&self, store: &PageStore) -> Result<PageWrite, RuntimeError> {
        let mut writer = store.writer();
        self.emit_continuation(&mut |page, _| Ok(writer.put(&page)?))?;
        Ok(writer.finish()?)
    }

    /// Resumes the continuation that `root` names under `directory`.
    pub fn open_continuation(directory: &Path, root: [u8; 32]) -> Result<Self, RuntimeError> {
        Self::from_continuation_pages(&PageStore::open(directory)?.read(root)?)
    }

    /// Resumes an unaudited V10 session from its pages.
    ///
    /// The pages are input: every section is decoded and the state is imported
    /// through the same checks a V9 snapshot passes.
    pub fn from_continuation_pages(pages: &[Page]) -> Result<Self, RuntimeError> {
        let (data, table) = decode_pages(pages)?;
        if data.recipe.system_registrations != crate::runtime_system_registrations() {
            return Err(RuntimeError::InvalidSnapshot(
                "runtime system registrations do not match compiled registry",
            ));
        }
        let config = data.recipe.config.clone().validate()?;
        let completed = data.recipe.completed_time;
        let mut state = RuntimeState::import_continuation(data, table)?;
        // A page set has one form. Anything import tolerated but would not write
        // itself, such as stray evidence or an unused address, is refused.
        let Some(table) = state.traces.table() else {
            return Err(RuntimeError::InvalidSnapshot(
                "only a V10 session has continuation pages",
            ));
        };
        let written = state.pages_over(table)?;
        if written.len() != pages.len() || written.iter().any(|page| !pages.contains(page)) {
            return Err(RuntimeError::InvalidSnapshot(
                "the page set is not the canonical form of its state",
            ));
        }
        state.use_default_field_workers();
        let mut runtime = Self::assemble(&config, state);
        runtime.restore_time(completed);
        runtime.counted_from_tick = completed.raw();
        Ok(runtime)
    }
}

impl RuntimeState {
    /// The pages of this state with its references resolved by `table`.
    pub(crate) fn pages_over(&self, table: &CausalHandleTable) -> Result<Vec<Page>, RuntimeError> {
        let mut pages = Vec::new();
        self.emit_pages(table, None, &mut |page, _| {
            pages.push(page);
            Ok(())
        })?;
        Ok(pages)
    }

    /// As [`Self::emit_pages`], with the table of this state.
    fn emit_saved(
        &self,
        keeping: Option<&mut Keeping<'_>>,
        sink: &mut PageSink<'_>,
    ) -> Result<(), RuntimeError> {
        let Some(table) = self.traces.table() else {
            return Err(RuntimeError::InvalidSnapshot(
                "only a V10 session has continuation pages",
            ));
        };
        self.emit_pages(table, keeping, sink)
    }

    /// Hands each page of this state to `sink` as soon as it is written. With
    /// `keeping`, pages whose digest is kept are taken there instead.
    fn emit_pages(
        &self,
        table: &CausalHandleTable,
        mut keeping: Option<&mut Keeping<'_>>,
        sink: &mut PageSink<'_>,
    ) -> Result<(), RuntimeError> {
        let exported = causafera_core::cost_profile::span("continuation.export");
        let mut data = self.export_without_hydrology_or_terrain();
        strip(&mut data);
        drop(exported);
        // Descent is relative to the anchor the state names.
        let anchored = data.physical_counters.latest_mana_trace.is_some()
            && table.anchor() == data.physical_counters.latest_mana_trace;

        for &(section, version) in SECTIONS {
            if section == SECTION_EXPERIMENT_MANIFEST && data.experiment_manifest.is_none() {
                continue;
            }
            if section == HYDROLOGY_SECTION_ID {
                let _cost = causafera_core::cost_profile::span("continuation.hydrology");
                let keeping = keeping.as_deref_mut();
                let workers = &self.field_workers;
                hydrology::encode(&self.hydrology, table, anchored, workers, keeping, sink)?;
                continue;
            }
            let _cost = causafera_core::cost_profile::span("continuation.sections");
            if section == SECTION_SPATIAL_CHUNKS {
                let out = Sliced::new(sink, page_key(section), version);
                spatial::encode(&data.spatial, &self.carrier_adapters, table, anchored, out)?;
                continue;
            }
            let dictionary = localise(&mut data, section, table, anchored)?;
            let payload = payload(&dictionary, &encode_section(&data, section)?);
            let version = if section == SECTION_RUNTIME_RECIPE {
                runtime_recipe_section_major(&data.recipe.config)
            } else {
                version
            };
            push_slices(sink, page_key(section), version, &payload)?;
        }
        Ok(())
    }

    /// Drops the handles neither a saved state nor a view would name. A resumed
    /// session holds exactly the saved ones, so nothing a later tick does can
    /// need another. A view also shows windows that are not saved.
    pub(crate) fn collect_handles(&mut self) -> Result<(), RuntimeError> {
        let _cost = causafera_core::cost_profile::span("continuation.collect_handles");
        let mut named = self.named_references();
        named.extend(self.surface_window_references());
        let mut world = self.observer_world_snapshot(self.advanced_through);
        named.extend(
            world
                .event_fields_mut()
                .into_iter()
                .map(|field| *field)
                // One already without an address is the view's to report.
                .filter(|trace| self.traces.address(*trace).is_some()),
        );
        self.traces.retain_handles(named)
    }

    /// Every event a saved state would name, repeats included.
    pub(crate) fn named_references(&self) -> Vec<TraceId> {
        let mut data = self.export_without_hydrology();
        strip(&mut data);
        let mut named = Vec::new();
        for &(section, _) in SECTIONS {
            if section == HYDROLOGY_SECTION_ID {
                hydrology::visit_references(&self.hydrology, &mut |handle| named.push(handle));
            } else {
                references::visit_references(&mut data, section, &mut |handle| {
                    named.push(*handle);
                });
            }
        }
        named
    }
}

/// Removes what no later tick reads.
fn strip(data: &mut RuntimeSnapshotData) {
    data.traces = CausalTraceSnapshot {
        next_event_id: 0,
        next_trace_id: 0,
        events: Vec::new(),
    };
    data.thermal.receipt_batches.clear();
    data.thermal.transfer_receipts.clear();
    data.thermal.conservation_receipts.clear();
    data.thermal.boundary_records.clear();
    data.material_surfaces.transitions.clear();
    data.material_surfaces.gate_transitions.clear();
    data.material_surfaces.thermal_transitions.clear();

    let counters = &mut data.physical_counters;
    counters.physical_events = 0;
    counters.mana_cell_changes = 0;
    counters.mana_physical_effects = 0;
    counters.resolution_changes = 0;
    counters.resolution_transitions = 0;
    counters.perceived_actor_features = 0;
    counters.subjective_actor_objects = 0;
    counters.actor_actions_committed = 0;
    counters.actor_actions_rejected = 0;
    counters.population_births = 0;
    counters.population_deaths = 0;
    counters.population_movements = 0;
    counters.actor_promotions = 0;
    counters.actor_demotions = 0;
    counters.material_activity_events = 0;
    counters.last_mana_changes = 0;
}

/// The dictionary of `handles`: their addresses in address order with their
/// flags, and the index each handle is written as.
#[allow(clippy::type_complexity)]
fn dictionary(
    handles: &[TraceId],
    table: &CausalHandleTable,
    anchored: bool,
) -> Result<(Vec<(EventAddressV1, bool)>, HashMap<TraceId, u64>), RuntimeError> {
    let _cost = causafera_core::cost_profile::span("continuation.dictionary");
    // Many carriers name the same event, so look each handle up once.
    let mut held = handles.to_vec();
    held.sort_unstable_by_key(|handle| handle.raw());
    held.dedup();
    let mut addressed = Vec::with_capacity(held.len());
    table.resolve_ascending(&held, |handle, address, descends| {
        addressed.push((address, anchored && descends, handle));
    })?;
    // A table holds one handle for an address. Handles follow commit order, so
    // this is close to sorted already.
    addressed.sort_unstable_by_key(|(address, _, _)| *address);
    let index = addressed
        .iter()
        .zip(0_u64..)
        .map(|((_, _, handle), position)| (*handle, position))
        .collect();
    let entries = addressed
        .into_iter()
        .map(|(address, descends, _)| (address, descends))
        .collect();
    Ok((entries, index))
}

/// Rewrites the references of one section into indices of its dictionary.
fn localise(
    data: &mut RuntimeSnapshotData,
    section: u16,
    table: &CausalHandleTable,
    anchored: bool,
) -> Result<Vec<(EventAddressV1, bool)>, RuntimeError> {
    let mut handles = Vec::new();
    visit_references(data, section, &mut |handle| handles.push(*handle));
    let (entries, index) = dictionary(&handles, table, anchored)?;
    visit_references(data, section, &mut |handle| {
        // Every handle of this section was resolved above.
        *handle = TraceId::new(index[handle]);
    });
    Ok(entries)
}

/// A page's content: its dictionary, then its body.
fn payload(dictionary: &[(EventAddressV1, bool)], body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + dictionary.len() * ENTRY_LEN + body.len());
    payload.extend_from_slice(&(dictionary.len() as u32).to_le_bytes());
    for (address, descends) in dictionary {
        payload.extend_from_slice(&address.encode());
        payload.push(if *descends { DESCENDS_FROM_ANCHOR } else { 0 });
    }
    payload.extend_from_slice(body);
    payload
}

/// Takes the pages of a state one at a time, each with its digest.
type PageSink<'a> = dyn FnMut(Page, [u8; 32]) -> Result<(), RuntimeError> + 'a;

/// Hashes `page` here and hands it on.
fn emit(sink: &mut PageSink<'_>, page: Page) -> Result<(), RuntimeError> {
    let digest = page.digest();
    sink(page, digest)
}

/// A section written piece by piece and handed on as the pages [`push_slices`]
/// would cut the whole into, without ever being held whole.
struct Sliced<'a, 's> {
    sink: &'a mut PageSink<'s>,
    key: PageKey,
    schema_version: u16,
    pending: Vec<u8>,
    ordinal: usize,
}

impl<'a, 's> Sliced<'a, 's> {
    fn new(sink: &'a mut PageSink<'s>, key: PageKey, schema_version: u16) -> Self {
        Self {
            sink,
            key,
            schema_version,
            pending: Vec::new(),
            ordinal: 0,
        }
    }

    /// Starts the section with its dictionary; then come [`Self::write`]s.
    fn dictionary(&mut self, entries: &[(EventAddressV1, bool)]) -> Result<(), RuntimeError> {
        self.pending = payload(entries, &[]);
        self.cut()
    }

    fn write(&mut self, piece: &Piece<'_>) -> Result<(), RuntimeError> {
        piece(&mut LittleEndianEncoder::new(&mut self.pending));
        self.cut()
    }

    /// Hands on every full page that more bytes follow.
    fn cut(&mut self) -> Result<(), RuntimeError> {
        while self.pending.len() > MAX_PAGE_PAYLOAD {
            let rest = self.pending.split_off(MAX_PAGE_PAYLOAD);
            let full = std::mem::replace(&mut self.pending, rest);
            self.hand_on(full)?;
        }
        Ok(())
    }

    fn hand_on(&mut self, payload: Vec<u8>) -> Result<(), RuntimeError> {
        let page = slice_page(self.key, self.schema_version, self.ordinal, payload)?;
        self.ordinal += 1;
        emit(self.sink, page)
    }

    fn finish(mut self) -> Result<(), RuntimeError> {
        let last = std::mem::take(&mut self.pending);
        if last.is_empty() {
            return Ok(());
        }
        self.hand_on(last)
    }
}

/// Hands on `payload` under `key` as pages of at most the page cap, numbered by
/// ordinal.
fn push_slices(
    sink: &mut PageSink<'_>,
    key: PageKey,
    schema_version: u16,
    payload: &[u8],
) -> Result<(), RuntimeError> {
    for (ordinal, slice) in payload.chunks(MAX_PAGE_PAYLOAD).enumerate() {
        emit(
            sink,
            slice_page(key, schema_version, ordinal, slice.to_vec())?,
        )?;
    }
    Ok(())
}

fn slice_page(
    key: PageKey,
    schema_version: u16,
    ordinal: usize,
    payload: Vec<u8>,
) -> Result<Page, RuntimeError> {
    Ok(Page {
        key: PageKey {
            page_ordinal: u32::try_from(ordinal)
                .map_err(|_| RuntimeError::InvalidSnapshot("a section has too many pages"))?,
            ..key
        },
        schema_version,
        payload,
    })
}

fn page_key(section: u16) -> PageKey {
    PageKey {
        domain_schema: u32::from(section),
        chart: 0,
        stable_partition: 0,
        page_kind: SECTION_PAGE_KIND,
        page_ordinal: 0,
    }
}

fn encode_section(data: &RuntimeSnapshotData, section: u16) -> Result<Vec<u8>, RuntimeError> {
    Ok(match section {
        SECTION_RUNTIME_RECIPE => encode_runtime_recipe_section(&data.recipe),
        SECTION_SPATIAL_CHUNKS => encode_spatial_section(&data.spatial),
        SECTION_MANA_FIELDS => encode_mana_section(&data.mana),
        SECTION_RESOLUTION_FIELD => {
            encode_resolution_section(&data.resolution, &data.resolution_policy)
        }
        SECTION_PATTERN_HISTORY => encode_pattern_history_section(&data.pattern_history),
        SECTION_PHYSICAL_COUNTERS => encode_physical_counters_section(&data.physical_counters),
        SECTION_ACTOR_OBJECTIVE => encode_actor_objective_section(&data.actors_objective),
        SECTION_ACTOR_SUBJECTIVE => encode_actor_subjective_section(&data.actors_subjective),
        SECTION_POPULATION_BOOTSTRAP => {
            encode_population_section(&data.population, &data.bootstrap)
        }
        SECTION_EXPERIMENT_MANIFEST => encode_experiment_manifest_section(
            data.experiment_manifest
                .as_ref()
                .ok_or(RuntimeError::InvalidSnapshot("no experiment manifest"))?,
        ),
        MATERIAL_SURFACE_SECTION_ID => encode_material_surface_section(&data.material_surfaces),
        SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS => {
            encode_experiment_recipe_mana_source_receipts_section(
                &data.experiment_recipe_mana_source_receipts,
            )
        }
        THERMAL_SECTION_ID => encode_thermal_section(&data.thermal),
        _ => return Err(RuntimeError::InvalidSnapshot("unknown page section")),
    })
}

/// A section's references, as they were stored, and its body.
struct Stored {
    dictionary: Vec<EventAddressV1>,
    body: Vec<u8>,
}

impl Stored {
    fn parse(
        payload: &[u8],
        entries: &mut BTreeMap<EventAddressV1, bool>,
    ) -> Result<Self, RuntimeError> {
        let truncated = RuntimeError::InvalidSnapshot("a page dictionary is truncated");
        let (count, rest) = payload.split_first_chunk::<4>().ok_or(truncated.clone())?;
        let length = (u32::from_le_bytes(*count) as usize)
            .checked_mul(ENTRY_LEN)
            .filter(|length| *length <= rest.len())
            .ok_or(truncated)?;
        let (listed, body) = rest.split_at(length);
        let mut dictionary: Vec<EventAddressV1> = Vec::with_capacity(length / ENTRY_LEN);
        for entry in listed.chunks_exact(ENTRY_LEN) {
            let address = EventAddressV1::decode(&entry[..EventAddressV1::ENCODED_LEN])?;
            let flags = entry[EventAddressV1::ENCODED_LEN];
            if flags & !DESCENDS_FROM_ANCHOR != 0
                || dictionary.last().is_some_and(|last| *last >= address)
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "a page dictionary is not canonical",
                ));
            }
            let descends = flags == DESCENDS_FROM_ANCHOR;
            if entries
                .insert(address, descends)
                .is_some_and(|held| held != descends)
            {
                return Err(RuntimeError::InvalidSnapshot(
                    "page dictionaries disagree about an event",
                ));
            }
            dictionary.push(address);
        }
        Ok(Self {
            dictionary,
            body: body.to_vec(),
        })
    }
}

/// Rebuilds snapshot data and the handle table from a page set.
fn decode_pages(pages: &[Page]) -> Result<(RuntimeSnapshotData, CausalHandleTable), RuntimeError> {
    let mut ordered = BTreeMap::new();
    for page in pages {
        if ordered.insert(page.key, page).is_some() {
            return Err(RuntimeError::InvalidSnapshot("a page appears twice"));
        }
    }
    let mut payloads = BTreeMap::<u16, Vec<u8>>::new();
    let mut next_ordinal = BTreeMap::<u16, u32>::new();
    let mut hydrology_pages = Vec::new();
    for (key, page) in ordered {
        if key.domain_schema == u32::from(HYDROLOGY_SECTION_ID) {
            hydrology_pages.push(page);
            continue;
        }
        let &(section, version) = SECTIONS
            .iter()
            .find(|(section, _)| u32::from(*section) == key.domain_schema)
            .ok_or(RuntimeError::InvalidSnapshot("unknown page section"))?;
        let ordinal = next_ordinal.entry(section).or_default();
        if key.chart != 0
            || key.stable_partition != 0
            || key.page_kind != SECTION_PAGE_KIND
            || key.page_ordinal != *ordinal
        {
            return Err(RuntimeError::InvalidSnapshot("a page is out of place"));
        }
        let rectangle_recipe = section == SECTION_RUNTIME_RECIPE
            && page.schema_version == RECTANGLE_RECIPE_SECTION_MAJOR;
        if page.schema_version != version && !rectangle_recipe {
            return Err(RuntimeError::InvalidSnapshot(
                "unsupported page section version",
            ));
        }
        *ordinal += 1;
        payloads
            .entry(section)
            .or_default()
            .extend_from_slice(&page.payload);
    }

    let mut entries = BTreeMap::new();
    let mut sections = BTreeMap::new();
    for (section, payload) in payloads {
        sections.insert(section, Stored::parse(&payload, &mut entries)?);
    }
    let hydrology_pages = hydrology::StoredPages::parse(&hydrology_pages, &mut entries)?;
    let body = |section: u16| {
        sections
            .get(&section)
            .map(|stored| stored.body.as_slice())
            .ok_or(RuntimeError::SnapshotAssembly(
                PersistenceError::MissingRequiredSection {
                    schema_id: u64::from(section),
                },
            ))
    };
    let (resolution, resolution_policy) =
        decode_resolution_section(body(SECTION_RESOLUTION_FIELD)?)?;
    let (population, bootstrap) = decode_population_section(body(SECTION_POPULATION_BOOTSTRAP)?)?;
    let mut data = RuntimeSnapshotData {
        recipe: decode_runtime_recipe_section(body(SECTION_RUNTIME_RECIPE)?)?,
        spatial: decode_spatial_section(body(SECTION_SPATIAL_CHUNKS)?)?,
        mana: decode_mana_section(body(SECTION_MANA_FIELDS)?)?,
        thermal: decode_thermal_section(body(THERMAL_SECTION_ID)?)?,
        // Decoded below, once the handles its pages refer to are issued.
        hydrology: HydrologyRuntimeState::disabled(),
        resolution,
        resolution_policy,
        pattern_history: decode_pattern_history_section(body(SECTION_PATTERN_HISTORY)?)?,
        physical_counters: decode_physical_counters_section(body(SECTION_PHYSICAL_COUNTERS)?)?,
        material_surfaces: decode_material_surface_section(body(MATERIAL_SURFACE_SECTION_ID)?)?,
        actors_objective: decode_actor_objective_section(body(SECTION_ACTOR_OBJECTIVE)?)?,
        actors_subjective: decode_actor_subjective_section(body(SECTION_ACTOR_SUBJECTIVE)?)?,
        population,
        bootstrap,
        traces: CausalTraceSnapshot {
            next_event_id: 0,
            next_trace_id: 0,
            events: Vec::new(),
        },
        experiment_recipe_mana_source_receipts:
            decode_experiment_recipe_mana_source_receipts_section(body(
                SECTION_EXPERIMENT_RECIPE_MANA_SOURCE_RECEIPTS,
            )?)?,
        experiment_manifest: sections
            .get(&SECTION_EXPERIMENT_MANIFEST)
            .map(|stored| decode_experiment_manifest_section(&stored.body))
            .transpose()?,
    };

    // Handles are issued in address order.
    let handles = entries
        .keys()
        .zip(0_u64..)
        .map(|(address, raw)| (*address, TraceId::new(raw)))
        .collect::<BTreeMap<_, _>>();
    for (section, stored) in &sections {
        let mut outside = false;
        visit_references(&mut data, *section, &mut |reference| match usize::try_from(
            reference.raw(),
        )
        .ok()
        .and_then(|index| stored.dictionary.get(index))
        {
            Some(address) => *reference = handles[address],
            None => outside = true,
        });
        if outside {
            return Err(RuntimeError::InvalidSnapshot(
                "a reference is outside its page dictionary",
            ));
        }
    }
    data.hydrology = hydrology_pages.decode(&handles)?;
    let anchor = data
        .physical_counters
        .latest_mana_trace
        .map(|trace| trace.raw() as usize);
    let table = CausalHandleTable::restore(entries, anchor)?;
    Ok((data, table))
}
