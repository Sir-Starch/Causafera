# Changelog

All notable changes to Causafera are documented in this file. No formal versioned release has
been published. This is a development changelog for an **Experimental pre-alpha** project.

## Format

This project follows a structured changelog format. Each entry includes:

- Phase reference (e.g., historical Phase 0, Phase 1);
- Category (ARCH, CORE, WORLD, BIO, etc.);
- Change description;
- Impact assessment;
- Related documents or RFCs.

## Unreleased

### Detailed Development: Performance redesign, closed

- Measured V9 against V10 on one build: the nine-chunk wet world's 100 ticks take 1.5 s against
  613 s, open in 43 ms against 725 s and hold 1.7 MB against 8.9 GB. V10 replays a tick to show its
  causal records, which a V9 bundle stores. `TODO-PERF-004` is closed.
- Recorded the warmed tails, device writes and historical query costs of the final campaign. A walk
  over more ticks than the replay cache holds replays all of them, and a checkpoint of a million-cell
  world stalls it for 7 to 9 s (`TODO-PERF-005`, `007`).
- Page compression moved to `zstd` 0.14.3, past advisories published for 0.13. Advisories that `main`
  also carries are `TODO-DEPS-001`.
- The README says how to keep a run on disk and what the legacy V9 format is still for.
- `rusqlite` 0.41.1 brings SQLite 3.54.1, past RUSTSEC-2026-0459. Histories have the same bytes and
  roots and the nine-chunk world the same timings.

### Detailed Development: Performance redesign, one replay at a time

- A session and its jobs replay history one at a time, since each replay holds a whole copy of the
  world. A later one waits and can be cancelled while it does.

### Detailed Development: Performance redesign, unchanging pages

- A continuation root no longer encodes the object registry and each chunk's ground again: on a
  262k-cell world it fell from 36 ms to about 22 ms.
- Each tick copied every chunk's ground; it is now shared. Live heap fell from about 1,000 to about
  915 B per cell and the million-cell world peaks at 2.5 GiB resident. Roots are unchanged.

### Detailed Development: Performance redesign, explanations beside a running session

- `DurableSession::explanation_job` takes an explanation as a job that reads the journal through a
  connection of its own. It answers for the head it was taken at while the session commits ticks.
  The existing explanation methods run the same job where they are called.
- The desktop observer no longer holds its session while an analysis replays history, so the run can
  be stepped and drawn meanwhile. An analysis is marked with the tick it was asked at.

### Detailed Development: Performance redesign, memory per cell

- A wet cell of the continuation runtime holds about 1,000 B of live heap, down from about 2,900.
  The million-cell world peaks at 2.7 GiB resident on 8 workers, down from 3.7. Tick times, roots
  and the saved form are unchanged.

### Detailed Development: Performance redesign, V10 is the default

- `run` and `save` make V10 histories. `--history-format v9` keeps the legacy runtime and bundle, and
  `resume` recognizes either.
- The world is the same: an unbroken V10 run and a V9 run of one seed agree on their counts and mana
  totals. The digest printed by a V9 run is replaced by the `continuation` and `physical` roots.
- A V10 history does not report ticks lost to a crash, and its running counts are not saved.

### Detailed Development: Performance redesign, the desktop observer runs V10

- The desktop session runs the continuation runtime, with its journal in a temporary directory. A
  tick of the session's world takes milliseconds where V9 took seconds. The last tick of an advance
  is run with its evidence, so the views still show what moved, and costs about 0.7 s.
- Events are shown by address. The event count and the two V9 digests are gone from the interface;
  the continuation root replaces the digests.
- The V9 export cap no longer ends a wet session: 512 ticks ran without a refusal.
- The surface-loop explanation of a session that founded its world answers from the windows the live
  state holds. It took up to 2 s over 512 ticks, against 49 s at tick 64 when it replayed them, and
  it describes the same window V9 does. A resumed session replays as before.
- Fixed: an unaudited V10 session could drop the address of an event its views still named, and then
  refuse to show them.

### Detailed Development: Performance redesign, the laboratory runs V10

- `causafera lab` runs the continuation runtime with every record kept. At each checkpoint the
  physical state and the activity counts equal those of a V9 run of the same experiment, checked
  over 1,000 ticks with the command's default parameters.
- The digests it reports are new ones: the physical root, the digest of the V10 records and the
  continuation root. The manifest is format version 2. Digests from earlier runs are not comparable.
- `Runtime::audited_checkpoint` gives these to a session that keeps its records.

### Detailed Development: Performance redesign, P8e parallel water plan

- The hydrology resolution plan is built on the field workers. Its contents are unchanged.

### Detailed Development: Performance redesign, P3m parallel page encoding

- The per-chunk pages of a V10 continuation are encoded and hashed on the field workers. A durable
  tick of the million-cell world falls below the one-second p95 gate after warm-up; before this it
  did not meet it with the journal on disk. Pages and roots are unchanged.

### Detailed Development: Performance redesign, P3l physical root

- V10 names the physical identity of a state: one root per domain and one of them all, without event
  references or counts of events. `create`, `open` and `resume` print it. A V9 and a V10 session of
  one world agree on it.

### Detailed Development: Performance redesign, P3k bounded serialization

- Saving a V10 session no longer builds its page set in memory: pages go to the store as they are
  written. On the million-cell world one save holds 10 MiB beside the state. Pages and roots are
  unchanged.

### Detailed Development: Performance redesign, P6m V10 observer protocol

- The protocol carries a V10 explanation with the events it cites (query kind 8), and the
  TypeScript package decodes all four V10 answers.

### Detailed Development: Performance redesign, P5i witness pages

- The witnesses of one tick are read a page at a time: `witness_page`, and `history tick --after`
  with `next` in the output.

### Detailed Development: Performance redesign, P6i V10 water explanation

- A V10 history explains its water as V9 does: `DurableSession::hydrology_explanation` gives the
  storage, forcing, conservation and transfer claims after the last tick, citing events by address.
- It also explains heat conservation, the founding and the material-surface loop. The loop's
  observation window is the replayed one and can start later than V9's.
- A surface's heat exchange and an earlier water or heat batch, named by event address, are
  explained too.

### Detailed Development: Performance redesign, P5h paged ancestry

- A V10 history answers what lies behind an event, not only its direct causes: `ancestry` and
  `more_ancestry` page through every cause back to genesis, newest first, within a tick and result
  budget, and `causafera history ancestry` prints the first page.

### Detailed Development: Performance redesign, P8d parallel unwitnessed tick

- The remaining serial stages of an unwitnessed V10 tick (receiver reductions, conveyance, coarse
  vertical passes, working-state collection, anchoring and trace installation) run over disjoint
  parts on the field workers. Results do not depend on the number of workers. `field_scale` measures
  a chosen rectangle: on 1,048,576 cells with 8 workers, p95 949 ms per tick and 3.67 GiB peak,
  2.37x one worker on the median. A second hydrology batch of one tick is now refused.
- A V10 session of 16 resident chunks or more starts with up to 8 field workers; before, every
  session computed on one thread unless a caller asked otherwise.

### Detailed Development: Performance redesign, P6g V10 runtime summary

- V10 sessions answer a runtime summary (`observer_scoped_summary`, wire query kind 7,
  `ScopedRuntimeSummary`) identified by the continuation root, with activity counted from
  `counted_from_tick`. A durable session returns its continuation root without re-encoding its state.

### Detailed Development: Performance redesign, P6f V10 world projection

- V10 sessions answer a world projection (`observer_scoped_world_snapshot`, wire query kind 6,
  `ScopedWorldSnapshot`): trace fields hold positions in a listed table of event addresses. Without
  an audit, `audited` is false and what the tick moved is absent. Legacy payloads are unchanged.

### Detailed Development: Performance redesign, P5g bounded replay cache

- A durable session keeps the ticks it has replayed and verified, up to 256 MiB, and answers
  `witnesses`, `evidence`, `event` and `parents` from them; `set_history_cache_limit` changes the
  bound and `history_cache_bytes` reads it. A repeated witness page of the W9 world takes about 2 ms
  against 1.1 s to replay it.

### Detailed Development: Performance redesign, P5f audited ticks

- Numbering the events of an audited V10 tick no longer builds ordered maps of cloned keys. A
  replayed tick of the W9 session takes about 290 ms against 380 before; event numbering, addresses
  and refusals are unchanged.

### Detailed Development: Performance redesign, P9e resolution plan memory

- The kept hydrology resolution plan no longer stores a constitutive key for every cell. A
  1,048,576-cell world peaks at about 3.9 GB against 5.4 before; results are unchanged.
  `HydrologyResolutionPlan::groups` now returns an iterator, and `members` looks up one group.

### Detailed Development: Performance redesign, P9c dry ground

- An unaudited V10 tick no longer lists or sorts demands on cells that hold no water, nor evaluates
  coarse blocks with nothing to move. The state it reaches is unchanged. Steady ticks of a dry
  256-chunk world took about 180 ms against 276 before.
- The cost counters report cells, demands on empty donors, skipped blocks and transfers that moved
  water.

### Detailed Development: Performance redesign, P9b rectangle active regions

- A V10 world may name its chunks as a rectangle of its chart (`ActiveChunkShape::Rectangle`), up to
  32 by 32 chunks, 1,048,576 hydrology cells. Such a recipe is runtime recipe section major 8; `Line`
  and `Area` recipes are unchanged. Legacy (V9) sessions refuse it.
- Hydrology chunk, cell and edge bounds and bootstrap stage targets now admit that size.

### Detailed Development: Performance redesign, P4e group commit

- PERSISTENCE, RUNTIME (experimental): `DurableSession` can commit ticks in batches on a writer
  thread (`Durability::Group`), with at most 32 ticks unforced. Forcing every tick stays the default.
- RUNTIME (experimental): `DurableSession::last_write` reports the rows, pages and bytes written.
- CORE, RUNTIME: a V10 commit resolves its event references in one pass over the handle table.
- RUNTIME (experimental): a durable session answers for an event, its causes and, page by page, its
  effects, from verified replay, stating how far each search looked.
- RUNTIME (experimental): `DurableSession::evidence` rebuilds what a committed tick moved and refused
  (water, heat and material surfaces, with conservation) and names every cause by event address.
- CLI (experimental): `history evidence` prints the claims and balances of one committed tick.
- RUNTIME (experimental): `DurableSession::replay` streams a range of committed ticks from one
  checkpoint and states the last tick it handed out.
- RUNTIME (experimental): `DurableSession::replay_job` gives the same range as owned work that runs
  on another thread while the session commits further ticks.
- OBSERVER (experimental): a V10 session answers `ScopedFieldRaster`, a field raster whose events are
  named by address, and advertises no legacy query kind.
- RUNTIME, CLI (experimental): `upgrade-to-v10` carries a V9 bundle on as a V10 history that computes
  what the V9 run would have, leaving the bundle unwritten; `upgrade-proof` says what it was made
  from.
- PERSISTENCE: a commit chain may begin after tick zero; its first commit must have no predecessor.
- CLI (experimental): `create --history-format v10`, `open`, `resume`, `history` and
  `archive verify --full` for V10 histories.
- GEOGRAPHY, CORE: a wet 9-chunk V10 tick went from about 17.2 to 13.6 ms by keeping the conveyance
  graph and the handle table's order instead of rebuilding and searching trees.
- DOMAINS, GEOGRAPHY, RUNTIME: a steady V10 hydrology tick with no audit tap no longer allocates for
  each resident cell (wet 9-chunk: 110799 to 6638 allocations per tick).
- GEOGRAPHY, DOMAINS: conveyance edges are held in key-ordered vectors instead of trees.
  `HydrologyConveyanceGraph::edges` now returns a slice.
- RUNTIME (experimental): a V10 session is no longer held to the legacy bound on transfers per tick,
  so wet worlds of more than about 33 chunks advance.
- RUNTIME (experimental): `Runtime::set_field_workers` spreads parts of a V10 hydrology tick over a
  thread pool without changing any result. Off by default.
- CORE, RUNTIME: a V10 tick names its events faster on large worlds (wet 81-chunk: 233 to 215 ms).
- GEOGRAPHY, DOMAINS: hydrology ticks no longer search trees for conveyance neighbours or block
  members (wet 9-chunk V10 tick: about 12.6 to 10.3 ms).
- PERSISTENCE (experimental): continuation pages are stored compressed (about 6.7x on a wet
  9-chunk world). No digest or root changes.
- RUNTIME (experimental): a V10 full audit numbers synthetic aggregation nodes within each tick,
  so its records equal the witnesses replayed for the same events.

### Detailed Development: Performance redesign, P2f bounded handle table

- RUNTIME (experimental): fixed a V10 session keeping every causal handle it issued. Memory grew
  without bound, about 0.7 MiB per tick on the wet 9-chunk benchmark; it now stays at 74 MiB over
  1,000 ticks. Saved state is unchanged.

### Detailed Development: Performance redesign, P7a dense lateral routing

- DOMAINS: hydrology's surface and groundwater routing keep per-cell values in flat arrays instead
  of ordered maps. Outputs are unchanged; a numeric routing pass no longer allocates per cell. On
  the wet 9-chunk benchmark a tick went from 42.2 to 29.2 ms (one machine, release build).
- RUNTIME: a numeric tick keeps the resolution plan and the terrain instead of rebuilding them, and
  anchors its values without ordered maps; conveyance release groups without per-edge maps. The same
  benchmark is at 17.2 ms per tick.

### Detailed Development: Performance redesign, P4a and P4b durable V10 sessions

- PERSISTENCE: `Journal` records one `CommitRoot` row per tick in SQLite (WAL, full
  synchronisation), leases its directory to one writer and verifies the chain it replays.
- RUNTIME (experimental): `DurableSession` commits every V10 tick durably, writes a checkpoint page
  set every 64 ticks by default and on open replays from the newest one, refusing a replay whose
  continuation root differs.
- RUNTIME, DOMAINS: fixed a V10 resume that saved different bytes than an uninterrupted run. The
  forcing-input fingerprint covered the origin's trace ID, which V10 renumbers on every resume. V10
  fingerprints the record instead (`forcing-input.v2`); V9 is unchanged and no water value moved.
- RUNTIME (experimental): V10 hydrology pages are split by chunk and into immutable, value and
  origin pages. V10 directories written before this change do not open.
- PERSISTENCE: test-only failpoints and a crash matrix for durable V10 sessions. A directory left
  before its genesis commit now reports that there is no journal.
- RUNTIME, PERSISTENCE: `DurableSession::save`, `open_report` and `scrub`.
- RUNTIME (experimental): `DurableSession::witnesses` rebuilds why a committed tick happened by
  replaying it from a checkpoint; `Runtime::advance_tick_witnessed` does the same for a live tick.

### Detailed Development: Performance redesign, P2a and P2b witness boundaries

- DOMAINS: `HydrologyEvolutionModel::advance` computes a hydrology tick without events, receipts or
  proposal keys, by the same code as `propose`. V9 behaviour is unchanged and the runtime does not
  call it yet.
- DOMAINS: `ThermalFieldSet::advance_evolution` does the same for a thermal tick.
- CORE: `CausalHandleTable` maps run-local handles to event addresses and answers mana anchor descent
  without retained parents. Runtime unit tests compare it with the V9 history walk; V10 ticks use it.
- RUNTIME (experimental): `Runtime::new_continuation(config, AuditTap)` commits ticks without V9
  history or evidence. Without audit, hydrology and thermal ticks build no witnesses. Its state is
  not persisted yet; `Runtime::new` and bundles are unchanged.
- RUNTIME: `Runtime::advance_tick` commits a tick without building a read model, and `run_ticks`
  now builds only the last one. A V10 session refuses the V9-shaped read models, exports and history
  handles.
- RUNTIME (experimental): a V10 session writes its continuation as pages and resumes from them
  (`Runtime::continuation_pages`, `from_continuation_pages`, `continuation_root`) and saves them to
  a directory (`save_continuation`, `open_continuation`). The caller keeps the root; there is no
  catalog or journal yet.
- CORE/PERSISTENCE: `CausalHandleTable::restore`, an incremental page tree (`PageMap`) and a bounded
  page codec.

### Detailed Development: Performance redesign, P1 contracts

- PERSIST/CORE: added definitions, with goldens, for V10 event addresses, causal ordering, cause sets,
  subjects, lineage, page keys and roots, and froze the V9 random-stream vectors. No V9 behaviour,
  format or digest changes, and nothing emits the new identities.
- TEST: every continuation field now has a recorded resume outcome.
- Contracts accepted: [RFC-PERSIST-003](docs/rfc/RFC-PERSIST-003.md) and
  [ADR-007](docs/adr/ADR-007.md), with additions to INV-014, INV-019 and INV-026 and scoped notes in
  the TRACE, PERSIST-002, HYDRO and EXPLAIN RFCs. They concern history V10, which is not implemented.

### Phase 0: Project Foundation

#### Documentation

- Created project vision documents (project-thesis, core-loop, isekai-targets, uniqueness);
- Created ontology documentation (world-ontology, domain-coverage-matrix, causal-carriers, lifecycle-audit, cross-domain-interactions, primitive-vs-emergent, unresolved-assumptions);
- Created architecture documentation (invariants, performance, determinism, data-oriented, observer, protocol);
- Created world documentation (geography-philosophy, spatial-hierarchy, coordinates, terrain, geology, hydrology, climate, ecology, settlements, mana-topology, world-generation-provenance, historical-bootstrap);
- Created biology documentation (architecture, morphology, physiology, development, heredity, reproduction, aging, death, pathogens, populations, demography);
- Created cognition documentation (attention, memory, salience, prediction, belief-inertia, goals, habits, trust, strategic-communication);
- Created language documentation (architecture, semantic-layer, lexicon, phonology, morphology, grammar, communication, lexical-innovation, semantic-drift, language-change, translation, writing-systems, language-bootstrap);
- Created epistemics documentation (architecture, knowledge-types, measurement, metrology, instruments, experiments, replication, science, writing, documents, document-lineage);
- Created isekai documentation (architecture, transfer-types, foreign-memory, imported-priors, translation-impact, historical-arrivals, causal-contamination);
- Created metaphysics documentation (identity, death-and-persistence, cross-world-continuity, attractors, gods-and-spirits, artifacts);
- Created simulation documentation (perceptual-features, emergent-concepts, technology-and-invention, maintenance);
- Created city documentation (parcels, buildings, streets, infrastructure-networks, maintenance, urban-growth, fire);
- Created society documentation (law, contracts, bureaucracy, records);
- Created explanation documentation (architecture, analytical-ontology, classification, explanation-ir, confidence, causal-summaries, glossing, deterministic-rendering, localization, optional-llm-surface);
- Created observer documentation (architecture, protocol, snapshots, backpressure);
- Created UI documentation (views, map-perspectives, language-inspection);
- Created analytics documentation (phenomenon-evaluation);
- Created performance documentation (philosophy, metrics, benchmarks);
- Created development documentation (codebase-memory, contributing, changelog);
- Created glossary and bibliography;
- Created root CONTRIBUTING.md and CHANGELOG.md.

#### Architecture

- Defined crate structure and dependency principles;
- Established hard invariants;
- Defined deterministic execution requirements;
- Specified data-oriented storage approach;
- Defined observer protocol boundaries.

#### RFCs

- Created placeholder RFCs for foundational systems.

#### ADRs

- Created initial Architecture Decision Records.

### Phase 1: Deterministic Simulation Kernel

#### CORE

- Implemented deterministic scheduler with phase-aware execution (`TODO-CORE-001`);
- Added [`Phase`] enum with fixed execution order and [`PhaseId`] identifier;
- Added [`System`] trait and per-phase registration API;
- Implemented [`RandomStream`] with ChaCha12 RNG keyed by `(world_seed, time, phase, system_id)`;
- Scheduler ticks deterministically in strict mode; identical config + systems → identical state;
- Updated [`Runtime`] to accept [`DeterministicConfig`].

#### WORLD

- Implemented coordinate primitives (`TODO-COORD-001`);
- Added [`WorldCoord`], [`ChunkCoord`], [`LocalCoord`] with integer math;
- Added bidirectional `WorldCoord` ↔ `(ChunkCoord, LocalCoord)` conversions;
- Added flat index for dense chunk array layout.

#### Testing

- Added 10 unit tests for scheduler determinism, phase ordering, and random stream independence;
- Added 6 integration tests for scheduler replay, seed divergence, and multi-system streams;
- Added 4 unit tests for coordinate roundtrips and chunk origins;
- Added 8 integration tests for coordinate conversions, distances, and edge cases;
- All tests pass under `--workspace --all-targets`.

#### Dependencies

- Added `rand` to workspace dependencies for deterministic RNG.

### Phase 2: Ontology Primitives and Generic Feature Representation

#### ONTO

- Completed primitive vs emergent inventory (`TODO-ONTO-001`);
- Updated `docs/ontology/primitive-vs-emergent.md` with structured Phase 1 and Phase 2 primitive tables;
- Updated `docs/ontology/domain-coverage-matrix.md` — Space, Time, Matter, Energy, Pattern marked Completed;
- Accepted `RFC-ONTO-001` with detailed primitive ontology and generic feature representation design.

#### CORE

- Implemented generic perceptual feature types in `causafera-types/src/features.rs`;
- Added `FeatureRelation` (Change, Magnitude, Direction, Variance, Periodicity, Synchrony, Recurrence, Duration, SpatialRelation, TemporalRelation, CoOccurrence, StructuralSimilarity, RelativeDifference, SequenceSimilarity);
- Added `FeatureValue` (Scalar, Direction, FrequencyBand, MagnitudeBand);
- Added `Persistence` (Fleeting, Brief, Moderate, Persistent, High);
- Added `Feature` struct tying relation, value, persistence, target entity, and ID.

#### WORLD

- Implemented primitive physical state types in `causafera-types/src/physics.rs`;
- Added `Temperature` (Kelvin, with Celsius conversion);
- Added `Orientation` (yaw, pitch, roll);
- Added `Velocity`, `AngularVelocity`, and `Motion`;
- Added `Material` (density, thermal conductivity, specific heat, hardness, porosity, composition by SubstanceId);
- No semantic material names introduced; all properties are measurable physical quantities.

#### Types

- Added `EntityId` and `SubstanceId` typed IDs to `causafera-types/src/ids.rs`;
- Added `serde_json` dev-dependency for serde roundtrip tests.

#### Testing

- Added 5 unit tests for feature type serde roundtrips and Direction3D math;
- Added 5 unit tests for physics type creation, conversion, serde roundtrips, and Material composition;
- All 39 workspace tests pass (10 core unit + 6 core integration + 15 types unit + 8 types integration).

### Phase 3: Spatial World Skeleton

#### WORLD

- Completed the authoritative spatial containment skeleton (`TODO-WORLD-001`);
- Added `SpatialLevel` for the exact World → Landmass → Basin → Region → Territory → Chunk → Parcel → Structure → Interior Space chain;
- Added a validated `SpatialHierarchyBuilder` that rejects skipped or invalid containment transitions;
- Added immutable `SpatialHierarchy` storage with dense nodes and contiguous child adjacency;
- Added constant-index parent lookup and direct child-slice traversal without per-node allocation;
- Added level-checked `PlaceId` ↔ `ChunkId` conversion;
- Replaced the placeholder world root with a seed-explicit `World` wrapper over the finalized hierarchy;
- Retained the world seed as minimal construction provenance without generating fake geography or history.

#### Testing

- Added 8 unit tests covering the complete hierarchy, parent/child traversal, interleaved construction order, transition validation, unknown parents, deterministic replay, chunk identity conversion, and world wrapping;
- All 47 workspace tests pass.

### Phase 4: Minimal Causal Geography

#### GEO

- Completed deterministic terrain generation contracts (`TODO-GEO-001`);
- Added fixed-point `ElevationMm` and `RoughnessMm` physical values plus property-linked `MaterialId` surface identity;
- Added dense `TerrainChunk` structure-of-arrays storage with exact surface-cell count validation and row-major access;
- Added compact per-chunk `TerrainGenerationProvenance` containing the world seed, generation trace, generator and parameter fingerprints, and ordered causal input traces;
- Added a batch-first `TerrainGenerator` trait and validated generation boundary that rejects output count, order, chunk identity, and provenance mismatches;
- Accepted `RFC-GEO-001` with the minimal terrain, determinism, provenance, and primitive/emergent boundaries;
- Did not add a terrain synthesis algorithm, geology, hydrology, climate, ecology, semantic material categories, or fictional geography.

#### Testing

- Added 7 unit tests covering dense field validation, row-major indexing, provenance, batch order and identity, deterministic replay, reordered output, and changed provenance.
- All 54 workspace tests pass.

### Phase 5: Biological Structural Model

#### BIO

- Completed body-segment structural primitives (`TODO-BIO-001`);
- Added fixed-point `SegmentLengthMm`, property-based `Joint` angular bounds, and complete `BodySegment` value views;
- Added validated `BodyStructure` structure-of-arrays storage with canonical parent-before-child topology;
- Enforced unique typed IDs, exactly one root, parent/joint consistency, positive length, finite orientation, ordered joint limits, and current orientation within limits;
- Accepted `RFC-BIO-001` with the Phase 5 causal, deterministic, performance, observer, and primitive/emergent boundaries;
- Did not add named anatomy, semantic segment or joint types, physiology, growth, injury, movement, species, social categories, or demo organisms.

#### Testing

- Added 10 unit tests covering canonical access, field validation, typed identity, topology, root/joint consistency, physical numeric constraints, joint ranges, and deterministic reconstruction.
- All 64 workspace tests pass.

### Phase 6: Ground Truth Events and Causal Provenance

#### CORE / TRACE

- Implemented deterministic Ground Truth event and causal provenance tracking (`TODO-TRACE-001`);
- Added strongly-typed `TraceId` and `EventId` identifiers;
- Implemented structure-of-arrays causal trace store (`CausalTraceStore`) with direct parent/child traversal and proposal keys (`RFC-TRACE-001`).

### Phase 7: Physical Access, Sensory Acquisition, and Bounded Attention Primitives

#### SENSE / COG

- Established physical sensory acquisition and accessibility filtering boundary (`TODO-SENSE-001`, `RFC-PERCEPT-001`);
- Implemented bounded attention mechanisms and `AttentionTargetId` (`TODO-COG-001`).

### Phase 8: Generic Perceptual Feature Extraction

#### PERCEPT

- Implemented generic perceptual feature extraction from sensory signals (`TODO-PERCEPT-001`);
- Extracted generic magnitude/change features while preventing Ground Truth identity exposure.

### Phase 9: Subjective Scene Construction

#### COG

- Implemented identity-free perceptual cue boundary and `SubjectiveScene` reconstruction (`TODO-SCENE-001`, `RFC-SCENE-001`, `RFC-COG-001`);
- Added subjective perceived object tracking (`PerceivedObjectId`) and subjective body schema / self-model architecture (`TODO-SCENE-002`, `TODO-SCENE-003`, `TODO-SCENE-004`).

### Phase 10: Working Context, Prediction, and Cognitive Continuity

#### COG

- Implemented fixed-capacity working memory context separate from episodic storage (`TODO-SCENE-006`);
- Added predictive world model, sparse prediction errors (`TODO-SCENE-005`), similarity-weighted episodic memory reactivation (`TODO-SCENE-007`), agency attribution (`TODO-SCENE-008`), and subjective temporal envelope (`TODO-SCENE-009`).

### Phase 11: Sparse Subjective Concept Formation

#### COG

- Implemented sparse prototype-based concept formation (`ConceptId`) and deterministic prototype revision (`TODO-CONCEPT-001`, `RFC-CONCEPT-001`).

### Phase 12: Beliefs and Subjective Causal Inference

#### COG

- Implemented fixed-capacity belief structures (`BeliefId`), evidence records (`EvidenceId`), belief inertia, subjective source trust, and fallible causal hypotheses (`TODO-COG-002`).

### Phase 13: Language Bootstrap and Communication Architecture

#### LANG

- Implemented historical language bootstrap with seed-deterministic form lineages and abstract phoneme inventory (`TODO-LANG-001`, `RFC-LANG-001`);
- Added physical form communication boundary separating speaker intent, utterance, and listener interpretation (`TODO-LANG-003`).

### Phase 14: Lexical Innovation and Semantic Inference

#### LANG

- Implemented communicative pressure accumulator, deterministic phonotactic coinage, and adoption/semantic drift tracking (`TODO-LANG-002`, `RFC-LANG-002`).

### Phase 15: Practice Representation and Evolution

#### PRACTICES

- Implemented evolvable practice programs (`PracticeId`) with deterministic proposal-only execution and lineage mutation (`TODO-PRACTICE-001`, `RFC-PRACTICE-001`).

### Phase 16: Measurement, Documents, and Epistemic Infrastructure

#### EPI / LANG

- Implemented socially constructed measurement units, fixed-point precision/uncertainty, and calibration ancestry (`TODO-EPI-001`, `RFC-EPI-001`);
- Implemented physical document copying with opaque glyph mark sequences and document lineages (`TODO-LANG-004`).

### Phase 17: Minimal Information-Sensitive Mana

#### MANA

- Implemented chunk-local fixed-point mana field responding to physical recurrence, timing, geometry, and spatial patterns (`TODO-MANA-001`, `RFC-MANA-001`);
- Added 6-neighbor stencil diffusion, decay, saturation, and trace-backed evolution.

### Phase 18: Causal Resolution Field

#### RES

- Implemented dynamic causal resolution field assigning simulation detail based on trace-backed causal relevance (`TODO-RES-001`, `RFC-RES-001`).

### Phase 19: Social Networks and Organizations

#### SOCIAL

- Implemented distributed, trace-backed social state tracking agent relations, roles, communication links, authority grants, property claims, institutional rules, and attested agreements (`TODO-SOCIAL-001`, `TODO-SOCIAL-002`, `RFC-SOCIAL-001`).

### Phase 20: Material Economy and City Infrastructure

#### ECON / CITY

- Implemented physical material flow contracts tracking inventory lots, same-material transfers, transformation ancestry, and labour contributions (`TODO-ECON-001`, `RFC-ECON-001`);
- Implemented physical city infrastructure topology tying parcels, buildings, and network nodes to material provenance (`TODO-CITY-001`, `RFC-CITY-001`).

### Phase 21: Historical Bootstrap

#### HIST

- Implemented deterministic historical bootstrap orchestration with canonical stage DAGs and committed stage receipts (`TODO-HIST-001`, `RFC-HIST-001`).

### Phase 22: Isekai Transfer and Imported Priors

#### ISEKAI

- Implemented cross-world transfer model with transfer plans/receipts and imported priors, strictly keeping subjective knowledge separate from local capability (`TODO-ISEKAI-001`, `TODO-ISEKAI-002`, `RFC-ISEKAI-001`).

### Phase 23: Metaphysical Experiments and Attractors

#### META

- Implemented identity persistence research contracts and stateful mana attractor research contracts (`TODO-META-001`, `TODO-META-002`, `RFC-META-001`, `RFC-META-002`).

### Phase 24: Long-Run Emergence Experiments

#### SIM / GEO

- Completed multiscale world spatial geometry (`TODO-GEO-003`, `RFC-GEO-002`);
- Implemented deterministic headless laboratory harness for long-run control/intervention experiments (`TODO-LAB-001`).

### Phase 25: Explanation Engine Expansion

#### EXPLAIN

- Implemented minimal typed Explanation IR, evidence states, confidence metrics, and localized deterministic rendering (`TODO-EXPLAIN-001`, `TODO-EXPLAIN-002`, `RFC-EXPLAIN-001`).

### Phase 26: Rich Observer UI

#### OBSERVER / UI

- Implemented versioned observer protocol, Protocol Buffer v1 transport (`TODO-OBSERVER-001`, `TODO-PROTO-001`, `TODO-OBSERVER-002`);
- Built Tauri 2 + React desktop observer application providing research-console inspection views (`TODO-UI-001`, `TODO-UI-002`).

### Detailed Development Program

#### CORE / RUNTIME

- Completed the **Actor Material Mana Loop** vertical slice (`plans/actor-material-mana-loop.md`, `TODO-SIM-001`), linking chart-qualified material surfaces, contact actions, physical signals, perception, and mana effects;
- Completed the **Local Mana-Material-Surface Coupling** vertical slice (`plans/local-mana-material-surface-coupling.md`), replacing global mana gates with per-surface local hysteresis gates, transition priors, observer deltas, and explanation claims;
- Refactored `causafera-runtime` into a modular architecture (`INV-042`), extracting actor subsystems, material surface, mana, pattern history, digests, resolution, and bootstrap into dedicated modules;
- Tightened workspace internal visibility by removing unused `pub(crate)` modifiers;
- Implemented deterministic binary persistence snapshot format v1 (`TODO-PERSIST-001`, `RFC-PERSIST-001`).
- Completed the **Conserved Multi-Resolution Hydrology** vertical slice (`plans/hydrology.md`, `TODO-HYDRO-001`, `RFC-HYDRO-001`): replaced the inert `HydrologyCell { water_table: f32 }` placeholder with geography-owned fixed-point surface/soil/groundwater/conveyance storage, derived hydraulic substrate coefficients, explicit persisted forcing records with opaque producer identity and largest-remainder allocation, a fixed nine-substage tick with head-driven lateral flow across same-chart chunk seams, an exactly-zero conservation residual per tick backed by full transfer receipts and a 16-ary terminal aggregation tree, conservative block-level resolution driven by the engine's own resolution field, a seventh canonical bootstrap stage, snapshot section `0x000F` v1 with byte-identical round trips and import revalidation, a whole-tick staging transaction that rolls a refused tick back entire, additive observer protocol-V1 fields 36-48 and world-snapshot fields 9-14 with a lossless unsigned raster band and a distinct response cap, and ten typed Explanation claim schemas with explicit insufficiency; digest schema bumped to v8; hydrology registered in `Phase::Physics` after every existing system so legacy stream keys are unchanged.
- Closed five hydrology snapshot-import integrity gaps found by an independent gate review of the slice above. The section decoder enforced every per-record bound but neither composed one, so eight retained batches could reserve two million receipt slots against a retention contract allowing 262,144 across all of them, and a forcing schedule could sit 128 times past `MAX_HYDROLOGY_TOTAL_FORCING_MEMBERS` while satisfying the per-record and record-count caps individually; both are now running totals checked before the vectors they bound are allocated. `HydrologyForcingSchedule` — the type owning the aggregate member cap and the two origin fan-in bounds — was exported and unit-tested but never constructed by the runtime, which holds its schedule as a plain record vector; its invariants moved into a borrowing `validate_forcing_records` that the import path now calls. Import additionally requires conveyance endpoints and outlets to be resident cells (an off-map outlet reached an unconditional residency expectation in the solver on the first tick that released through it), the retained batch window to be contiguous and to end at the field set's own counter with every receipt filed under its own batch, the state's grid metrics and forcing records to match the configuration that bootstrapped them, and every trace anchor — per bucket, per conveyance edge, per resolution entry, per retained receipt, and each batch's own key — to name an event the store holds, with forcing origins required to be the bootstrap stage's origin event under its one producer policy. Import also holds the state's resolution policy to the recipe's, because the policy is what every imported level is checked *against*, so a section carrying its own decided whether its own detail was acceptable. Nine specific `RuntimeError` variants; `hydrology_import_validation` grew from 13 to 28 tests. A scoped re-review then found the composed forcing-member cap closed on the section decoder but not on the recipe decoder, which persists the same schedule as configuration: `HydrologyConfig::validate` holds the aggregate but is handed the schedule only after every member vector exists, so a forged recipe of 8,192 records at 4,096 targets reserved thirty-three million members before reaching it. The set of accepted states is unchanged; the allocation is now bounded on both paths. Separately, `a_state_over_the_hydrology_section_bound_is_refused` asserted that a real session's section is *within* its bound — unfalsifiable and the opposite of its name — and now drives the refusal through a lowerable section budget beside the existing snapshot budget.
- Made water visible in the Observer. The hydrology slice had shipped every read model the chart needed — a whole-session summary, a bounded per-cell delta window, transfer and conveyance summaries, and three `FieldRaster` kinds — and nothing in the frontend read any of it. Added a `hydrology` lens group drawing surface water, soil water and groundwater from the per-cell lattices; the chart now opens on measured relief with surface water and contours over it, because water needs ground under it to mean anything and the surface lens paints only where water stands. That required teaching the renderer to composite an overlay's continuous field: it had only ever read `surface` from the primary lens, so a surface returned by an overlay was built and discarded with no error anywhere — the layer contract in `docs/ui/map-lenses.md` now states which layers are consumed in which mounted position, which is what was missing. The per-cell delta window is deliberately *not* a lens: it is capped at 64 entries taken in canonical address order, so on a nine-thousand-cell chart its marks would cluster in one corner and read as a claim about geography that the selection rule produced — it is presented as a table in Flux instead, where ordering reads as ordering. Water lattices carry their values in the lossless unsigned band (`BigUint64Array`), so `unsignedSurfaceField` converts to doubles only to paint while `unsignedPeak` and `unsignedChunkTotal` keep the exact counts for signatures, legends and panels. Every surface states volumes rather than depths: a depth is a volume over a cell area, the `HydrologyGridMetric` carrying that area is declared per chart, and it is not projected — turning one into the other on this side of the wire would be an invented number. The Observatory reports the four storages, the exact conservation residual and the latest applied forcing record with its origin trace; Flux reports every movement with requested, accepted and unaccepted volumes, so a limiter that engaged is visible as such rather than indistinguishable from a process with nothing to do; the chart inspector sums the selected chunk's three storages from the lattices it already holds. A seventh signal hue was added for water — placed by searching the sRGB cube under the palette's own criteria rather than by eye, landing on its lightness and chroma floors with a worst separation of 0.064 OKLab across normal, protanopia and deuteranopia vision, which is wider than two separations the palette already ships. The desktop session now configures hydrology on — declared parameters and a scheduled rainfall, not a fixture — since an instrument pointed at a world with no water can only demonstrate its own empty states; the runtime default stays disabled and headless runs are unaffected. Its parameters are chosen for the reading rather than against the 256 MiB export cap: a hydrology-enabled session reaches that cap sooner the more water it moves, but the ceiling is an engine limit with its own plan against it, and shaping the interface around it would ship a duller demonstration permanently to accommodate something temporary. Where the cap does engage today the tick is refused whole and the observer reports it as a limit rather than as a fault; nothing else in the frontend assumes it exists, and the one place a number is pinned to it — the replay capture's default length — says so and says to raise it when the cap moves.
- Completed the **Bounded Conserved Thermal Storage and Same-Chart Transfer** vertical slice (`plans/conserved-thermal-energy-carrier.md`): added fixed-point `ThermalEnergy` carrier, finite historical-bootstrap `ThermalReservoir`, conservative six-face intra-chunk and same-chart cross-chunk diffusion, exact conservation accounting with per-tick zero-residual verification, real causal-batch rollback coverage, authoritative current-batch outside-region boundary records, atomic batch commit via `CausalTraceStore`, snapshot section `0x000E` v1, observer summary/delta projection, and `THERMAL_CARRIER_CONSERVATION_SCHEMA` Explanation claim; digest schema bumped to v5; thermal systems registered in `Phase::Physics` as global IDs 9 and 10.
- Fixed four thermal snapshot-import integrity gaps found by independent review: unchecked receipt signed-flux transitions, an unbound latest-batch receipt/current-field-energy binding, unchecked reservoir-budget subtraction, and duplicated boundary-neighbor geometry in `causafera-runtime` now reusing `causafera-domains`' authoritative `ThermalFieldSet::boundary_neighbor_keys`; also closed a follow-up gap where non-latest-batch transfer receipts did not bounds-check `cell_index` against the field. See `TODO-THERMAL-006` for the remaining, out-of-scope aggregate conservation-total cross-validation gap.
- Corrected the mana chunk seam and the diffusion budget (`TODO-MANA-002`). The seam was not the reflecting wall the backlog recorded — `apply_boundary_exchange` has always moved mana across same-chart faces — but it conducted 2.58x the interior rate, transferring a half-difference term on top of an outgoing budget the interior stencil had already distributed in full, while `neighbor_indices` clipped at the chunk edge so a face cell divided its share among five neighbours instead of six. An open face is now counted in the cell's neighbour count and the exchange delivers exactly that one share, read from the pre-diffusion values, which also removes a dependence on face visit order. Separately, diffusion had been destroying up to `count - 1` units per cell per tick by subtracting an undivided outgoing budget against truncated incoming shares. Re-measurement inverts the recorded `chunk_extent` evidence: total mana now rises with the lattice and is flat from extent 12, so the default extent 3 underestimates by 15.8% rather than overestimating by 11%;
- Replaced the mana diffusion stencil with an isotropic one (`TODO-MANA-003`). The six axis neighbours propagated on the L1 ball, so a point source spread as an octahedron and every mana isoline would have been diamond-shaped. The stencil is now eighteen neighbours — six faces at weight 2 and twelve edges at weight 1 — the smallest exact-integer solution of the fourth-order isotropy condition `f == 2e + 8c`, keeping floating point out of the authoritative path and the stencil out of diagonally opposite chunks. Measured by the fourth-moment ratio `<x^4> / 3<x^2 y^2>`, the old stencil reads 1.28 against the new one's 1.00. The boundary exchange generalises with it, walking every directed step that leaves a chunk exactly once instead of pairing three positive faces;
- Made the world seed reach the running simulation (`TODO-RUNTIME-002`, `plans/terrain-carrier-participation.md`). The seed reached terrain generation and terminated there: `PhysicalPatternSystem::execute` filled `pending_samples` only from `MaterialSurfaceCarrierAdapter`, no registered system consumes the scheduler's `RandomStream`, and six seeds produced a byte-identical physical digest, total mana and behaviour after 192 ticks. The terrain carrier now participates as a **standing** structure, presented at the mana field's own lattice: one sample per plan-view column, magnitude equal to the column's mean relief contrast, material discontinuity and roughness, fingerprint derived from its dominant surface material and quantised roughness class. Featureless ground emits nothing — the former constant magnitude floor is removed. Terrain samples reach `pending_samples` but deliberately not `PhysicalPatternHistory` or `physical_events`, both of which retain change: a structure that is merely still there has not happened again, and retaining it was measured to let the recurrence and periodicity channels score the carrier's read cadence, running total mana to twenty-one times the contact-driven baseline and collapsing gate transitions from 32 to 3. Participation is the persisted `RuntimeConfig::terrain_participation` contract (`Standing` by default, `Inert` retaining the recorded prior behaviour); the runtime recipe snapshot section major rises from 4 to 5. Six seeds now give six distinct physical digests, six distinct total manas from 50 416 to 116 189, and three distinct behaviour tuples, while the same seed still reproduces identically. Cost at the default `chunk_extent` 3 is single-digit percent per tick, measured over six runs at 7.0% to 9.4% with one 17.3% outlier; above it the growth is the price of a genuinely populated field — one causal event per changed mana cell — not of the carrier, whose projection is derived once. Two defects were fixed on the way: `TerrainBootstrapStage` hard-coded `field_extent` 3 over the configured `chunk_extent`, and the position function shared by both carriers decomposed a mana cell index as a `CHUNK_SIZE`-wide raster, which was a stride comb for terrain and simply wrong for any material-surface cell index above zero;
- Gave every mana cell change causal ancestry (`TODO-MANA-005`). The cross-chunk boundary exchange attributed a delivered share to the two participants' `last_change` alone, and a cell injected for the first time has no previous change to point at, so the share it handed across a seam arrived with an empty cause list and the runtime committed it as an ordinary mana event with no parents — four such events on seed 7 over 24 ticks, with the terrain carrier standing and inert alike, and none with a single active chunk. The exchange now carries what produced the value that crossed, this tick's injection causes included, and the receiving side contributes its own; `propose_evolution` fails closed with `ManaError::UnattributedChange` on any change that still has no cause, at both the field and the field-set boundary. That guarantee rests on a cell holding mana only because some commit put it there, so a field imported with a non-zero intensity and no trace is now rejected rather than spreading what it cannot attribute. The stated determinism consequence was wrong in one respect: causes enter the history digest and not the physical one, so every world's history digest changes while the physical digest, total mana and every behavioural count are unmoved. Opened `TODO-MANA-006` for an adjacent defect found while measuring — seam delivery does not apply `maximum_intensity`, so a saturated field can finish 3.4% above its own ceiling;
- Decided the mana lattice and kept `chunk_extent` at 3 (`TODO-MANA-004`). The question the decision was written to answer stopped existing when the standing terrain carrier landed: the carrier presents itself at the mana lattice's own resolution, so the extent no longer only samples the field, it sets how finely the field reads the ground. Total mana then runs 82 679, 154 901, 926 121, 2 158 238 and 8 117 028 at extents 3, 4, 6, 8 and 12, and comparing a coarse field against a fine reference measures two things at once. `extent_decision.rs` was rewritten around three questions that do have answers, and all three came back against refining. Fidelity: against the exact reading at extent 32, the terrain's structural variation survives at 1.9% to 18.6%, which is only 2.20x to 1.32x what averaging pure noise would retain, and the ratio *falls* as the lattice refines — the coherent structure is already captured at extent 3 and a finer lattice resolves cell-scale noise, the same finding `TODO-GEO-004` reports from the terrain side. Discrimination: distinct behaviour tuples across six seeds run 3, 3, 1, 2 and 1, so at extent 6 and above every world produces identical gate crossings, transitions, conditions, actions and population, because a finer lattice pushes 8% to 24% of live cells past a gate threshold of 4 096 and the gate latches open in the first ticks. Cost: 5.9x at extent 6 and 29.0x at extent 12, dominated by one committed causal event per changed mana cell per tick. The prior decision of extent 6, with its 98.1% convergence and 94% cost, is void — measured on a field no carrier populated, against a convergence criterion that no longer means anything. Nothing is applied, so no fixtures or replay evidence change. Opened `TODO-MANA-007` for what the measurement identified as the binding constraint: the response and gate constants were calibrated when nothing populated the field;
- Projected the terrain and mana lattices to the observer and gave the chart a second dimension (`TODO-OBS-001`, `plans/observer-field-raster-map.md`). `Runtime::observer_world_snapshot` reduced the terrain carrier's 1 024 elevations, materials and roughness values to a minimum, a maximum and a mean before the observer saw any of it, so one flat tint per chunk was the honest drawing of everything the map had. An additive `FieldRaster` query kind now projects one chunk of one field at a time: terrain elevation with roughness as a second band, at the carrier's own 32 x 32 lattice or a block-mean reduction of it, and the mana volume whole at its configured extent with the trace that last changed each cell. Values travel as packed ZigZag varints of successive differences, measured at 3 369 bytes per chunk for elevation and roughness against 8 192 raw and 181 bytes for the mana volume. The runtime performs one reduction, the block mean, and deliberately not the plan-view reduction of the mana volume: a column sum and a column maximum answer different questions, so the choice stays a reading of the field and the map offers both, each labelled. `RuntimeConfig::active_chunk_shape` adds `Area`, the square block of `(2 * radius + 1)²` chunks, which the observer session opts into; the default stays `Line`, so no recorded fixture or replay-verified experiment moved. A Euclidean disc was rejected because at radius 1 it is a five-chunk cross. Two dimensions exposed a latent defect in `chart_chunk_hash`: a sign-extended `-1` is all ones on every axis, so `(-1, -1, 0)` collided with `(0, 0, 0)` and the mana cell object identity validator rejected the first area-shaped runtime — the x term is unchanged and the off-line terms are zero at zero, so every line-shaped chart keeps the identity it was recorded with;
- Bumped the pinned Rust toolchain from 1.85.0 to 1.97.1 (`rust-toolchain.toml`) to track the newest stable release. The repository's `rust` CI job installs `dtolnay/rust-toolchain` with no explicit `toolchain` input, so it always resolves to the current stable release regardless of `rust-toolchain.toml`; this bump brings local/`rust-toolchain.toml` reproducibility back in line with what CI already runs, rather than pinning CI backward. Fixed the resulting new lints: two `clippy::manual_unwrap_or` occurrences (`causafera-analytics`, `causafera-lab`), one `clippy::useless_conversion`-style explicit `.into_iter()` on a `zip` argument (`causafera-cognition`), and four `clippy::collapsible_if` occurrences rewritten using stable 2024-edition let-chains (`causafera-runtime`).
- Made terrain elevation, roughness and material continuous across chunk boundaries (`TODO-GEO-005`, `plans/terrain-chunk-boundary-continuity.md`). `terrain_cells` computed its ridge term from a cell's chunk-local `x`/`y`, always reset to `0..32`, and reached the chunk only through a seed XOR — `terrain_seed ^ chart_chunk_hash(chunk)`, computed identically at both `runtime_carrier_adapters` and `TerrainBootstrapStage::bootstrap` — so every chunk repeated the same diagonal ridge shifted by an unrelated offset. Measured at seed 7: the east edge of chunk (−1, 0) read +13.1 m … +19.5 m against −13.5 m … −13.7 m on the abutting west edge of chunk (0, 0), a ~30 m step where the mean interior neighbour step is 1.6 m. The generator now keys its per-cell hash on each cell's chart-local position — `chunk.chunk.world_origin()` plus its local index — and a `chart_seed` that varies by chart, not by chunk; both call sites stopped XOR-ing `chart_chunk_hash` into the generation seed, since a per-chunk seed term would have reintroduced the same boundary jump even with a continuous ridge. Re-measured: boundary step mean 1806 mm against interior step mean 1617 mm — the same order of magnitude, and in fact lower. `TerrainGeneratorFingerprint` moved to `0x2407_0001`; no checked-in fixture or replay capture exists in the repository, so none needed regeneration, but two downstream tests that had pinned incidental values from the old generator's output were re-pointed against measured evidence. `TerrainBootstrapStage`'s bootstrap-event fingerprint still uses `chart_chunk_hash(chunk)`, kept deliberately separate from the pure `terrain_seed` now passed to generation: reusing the plain seed for both, tried first, made the default observer session's `terrain_seed = 0` collide its bootstrap event's before/after fingerprints and panic on every default-seed launch, caught by running `desktop:dev` and now covered by `a_world_bootstraps_at_the_zero_seed`. Opened `TODO-GEO-006`: the standing carrier's `terrain_structure` magnitude still computes an edge cell's contrast from neighbours within its own chunk only, so it cannot yet see the continuity this change gives the field itself.
- Gave the terrain structure carrier real cross-chunk neighbours (`TODO-GEO-006`, `plans/terrain-structure-cross-chunk-neighbours.md`). `elevation_contrast` and `material_difference` indexed only the one `TerrainChunk` passed to `TerrainCarrierAdapter::new`, dropping a direction entirely at a chunk edge, so an edge cell's `structure` — the standing carrier's mana-facing magnitude — was drawn from at most 2-3 real neighbours where an interior cell has 4, even after `TODO-GEO-005` made the underlying elevation continuous. `TerrainCarrierAdapter::new` and `project_columns` now take a `BTreeMap<ChartChunkCoord, TerrainChunk>` of sibling terrain; `neighbor_cells` resolves each of a cell's four axis-aligned neighbours from that map via `ChartChunkCoord::same_chart_neighbor`, mirroring `causafera-domains::mana`'s existing `OpenNeighbors` idiom, with a missing entry dropping that direction exactly as before rather than inventing a value. Recomputing a missing neighbour from the deterministic generator formula was considered and rejected: `TerrainChunk` is data, not a cached formula evaluation, and a hand-built test fixture already proves the two can diverge. `TerrainBootstrapStage::bootstrap` and `import_carrier_adapters` — the two call sites whose adapters ever reach a live or resumed runtime — now generate or decode every sibling chunk before building any one adapter; `runtime_carrier_adapters`, whose output is unconditionally overwritten by bootstrap before anything reads it, passes an empty map rather than being restructured for no observable effect. Measured: 2 of 9 lattice columns in a boundary chunk change `structure` once its real neighbour becomes visible, the mana field shifts only at the boundary-touching extremes, and bootstrap wall-clock is unchanged within run-to-run noise at every `active_chunk_radius` from 1 to 4. No existing test needed re-pointing.
- Recalibrated the local mana effect gate against a populated field (`TODO-MANA-007`, `plans/mana-gate-calibration.md`). `TODO-MANA-004`'s evidence framed this as field-wide saturation — share of live cells above the gate climbing from 0% to 24% as the lattice refines — but `ManaEffectsSystem::execute` reads only cell 0 of each contacted material surface's field, never the field-wide distribution. Measured against that actual population across six seeds and five candidate lattices, the constants inherited from before `TODO-RUNTIME-002` (4096/2000) already discriminated worlds at four of five lattices, including the production default; the one real failure was the coarsest lattice tested, where the population's mean sat above the threshold. `effect_threshold`/`effect_hysteresis` moved to 6144/1536 — the only point in a sweep that discriminates at all five lattices simultaneously, confirmed as a neighbourhood plateau rather than a spike, and re-verified end-to-end against real production runs on the exact five-field behaviour tuple the original evidence used: distinct tuples across the six seeds move from 2, 2, 3, 2, 1 to 4, 3, 3, 4, 4 at extents 3, 4, 6, 8 and 12. Response channel weights, diffusion, decay, the stencil and the lattice are untouched. `different_seeds_produce_different_worlds_not_one_world_with_two_terrains` needed re-pointing: its hand-picked seed pair (7, 30) collapsed onto one behaviour tuple under the recalibrated gate — the exact defect this change fixes — and was moved to (7, 5).
- Bounded seam-delivered mana at the field's own saturation ceiling (`TODO-MANA-006`, `plans/mana-seam-saturation-ceiling.md`). `diffuse_cell` clamped a cell fed from inside its own chunk to `0..=maximum_intensity` at the end of its own computation, but `apply_exchange_delta` added a cross-seam share straight into the receiving proposal with no ceiling of its own; measured on two adjacent extent-3 chunks with every cell seeded at a `maximum_intensity` of 1 000, seam-fed cells finished above it. A refund-to-giver or persisted-ledger design was considered, per the TODO's own framing, and rejected: the interior path's clamp already discards excess without refunding a contributing neighbour when it engages, and the seam conservation test (`diffusion_alone_conserves_mana_across_a_seam`) sets `maximum_intensity = i64::MAX / 4` and never exercises the clamp at all, so a plain clamp does not in fact reopen `TODO-MANA-002`'s conservation defect (a different mechanism — truncation loss, not ceiling loss). `apply_exchange_delta` now clamps its running total to `0..=maximum_intensity` after every delivery, the same bound the interior path already applies once; because addition is commutative, this is order-independent even where several distinct neighbouring chunks feed one chunk-corner or -edge cell at once, dissolving the "which giver is refused" problem without a new rule. Verified inert at production scale: physical digest, history digest, total mana and every behaviour metric are byte-identical before and after the fix across all six standard seeds and both gate configurations at the production `chunk_extent` of 3, compared via a throwaway `git worktree` checkout of the pre-fix commit.
- Investigated `TODO-PERF-001` and drafted `plans/performance-baseline-and-digest-cost.md` (Draft, not yet implemented). Swept the validated `RuntimeConfig` space and found two concrete issues rather than a general "add more benchmarks" gap: `RuntimeConfig::validate()`'s independent `actor_count ≤ 128` / `sensor_count ≤ 16` bounds admit combinations `causafera-cognition`'s `MAX_SCENE_CUES = 64` cap cannot execute (e.g. `actor_count=64, sensor_count=1` constructs successfully and then fails on the first tick), and `RuntimeState::snapshot` — called by every `Runtime::tick()` and every observer-poll `Runtime::snapshot()` — unconditionally recomputes both `physical_state_digest` and `history_digest` from scratch each call; `history_digest` alone already accounts for 46% of tick time in the very first 64-tick batch of the smallest possible workload and grows to 87% by tick 512 from trace-store accumulation, with per-tick wall time rising 6.8x over that span at a fixed, unchanging config — driven mainly by that trace-store growth, with a smaller additional contribution from `physical_state_digest`'s own unbounded (and, per the plan, not-yet-fixed) growth via unpruned `thermal_receipts`/`thermal_conservation_receipts` maps. Also found the shipped `material_surface_loop_benchmark`/`benchmark.rs` harness takes no repeated measurements (reproduced a physically-impossible negative observer-overhead delta from single-run noise) and shares one process across its two measured RSS cases, so its second-mode peak-RSS figure is polluted by the first mode's already-torn-down `Runtime`; and that `.github/workflows/benchmarks.yml` runs the ignored test suite but persists no benchmark output for comparison across commits, despite `docs/performance/benchmarks.md`'s existing Reporting requirements. No `crates/`/`apps/` source file changed in this investigation; all instrumentation used to gather these numbers was written, run, and reverted before this and the accompanying documentation updates were made — the working tree as a whole is not clean, only the source tree is;
- Generated surface material as spatially coherent regions instead of per-cell noise (`TODO-GEO-004`, `plans/coherent-surface-material-regions.md`). `terrain_cells` derived material from the same well-mixed per-cell hash driving elevation, measured at 6.5%–6.75% same-material neighbours against 6.25% expected by chance over sixteen materials — no more coherent than noise, and a de facto constant floor in `terrain_structure`'s `material_delta` term (50.0 of a mean 204.4, essentially flat across seeds) that the function's own doc comment says should not exist. Replaced with a bounded Worley (cellular) partition — chart-scoped coarse feature points, jittered within their own coarse cell, searched over a provably-sufficient 5x5 (Chebyshev-2) neighbourhood, not the more common but unproven 3x3 — continuous across chunk boundaries by construction, the same chart-position idiom `TODO-GEO-005` established for elevation. `MATERIAL_REGION_SIZE` (16) chosen from a sweep against same-material rate and the mana column footprint. Real production same-material rate rises to 93.0%–94.1%, with the chunk-boundary rate (90.6%) the same order as the interior rate (93.1%) — no continuity artifact; same-material slightly overstates true region coherence (two different regions can share a material by chance), measured directly at 92.1% material against 91.7% region — a 0.4-point gap. Re-measured `extent_decision.rs` immediately before and after under identical conditions: the mana lattice's fidelity-vs-noise ratio improves at every candidate extent (extent 6: 1.15x → 1.59x; extent 8: 1.23x → 1.52x), which flags `TODO-MANA-004`'s "extent stays 3" decision for its own re-review without reopening it here. Three pre-existing tests needed attention: a recipe-source isolation test that never actually set terrain `Inert` (fixed by setting it, matching its own stated intent), a below-threshold test's pinned incidental intensity moving a second time (182 → 154), and a seed-discrimination test whose hand-picked pair collapsed a second time, rewritten to sweep eight seeds against a non-collapse claim with its independently-too-short 48-tick duration raised to 192, matching `extent_decision.rs` and `mana_gate_calibration.rs`.
- Landed the first two waves of `plans/performance-baseline-and-digest-cost.md` (`TODO-PERF-001`): a checked-in benchmark harness, and a construction-time rejection for configurations the runtime cannot execute. Wave 1 replaced the investigation's deleted scratch probes with `crates/causafera-runtime/examples/performance_baseline.rs`, plus two `pub` measurement surfaces in `benchmark.rs` — `measure_digest_cost`, and a `canonical_state` on each measurement that `benchmark_validation.rs` now checks for equality across the two observer modes, so the harness cannot report an overhead delta between two runs that did not compute the same thing. It reports mean/median/stddev over N=20 repetitions with the case order cyclically rotated per pass, and one subprocess per (case, repetition) pair, because the shipped harness's shared-process `/proc/self/status` reads made the second mode's peak RSS a reading of the first mode's already torn-down `Runtime`. Wave 2 then closed the validation gap: a per-actor cue batch is exactly the acquired sample count, since `GenericFeatureExtractor::extract` adds a `Change` feature only for a sample pair at strictly increasing times and `acquire_signals` discards any signal whose time is not the acquisition's own, so no single batch can contain two — which makes the worst case `sensor_count * (actor_count + active_chunk_count)`, one aperture per sensor over every promoted actor's object plus, since `MaterialSurfaceBootstrapStage` creates one surface per active chunk, every surface that has registered contact. `RuntimeConfig::validate` rejects anything past `MAX_RUNNABLE_SCENE_CUES` (the smaller of `MAX_SCENE_CUES` and `MAX_ATTENTION_CANDIDATES`, both 64) with `RuntimeError::SceneCueBudgetExceeded`, naming both terms and the knobs that relieve them; the cognition-layer cap stays as the backstop, covered by its own test. The bound is exact where it can be attained — the validation boundary reproduces the harness's exhaustively measured first failure at 64, 32, 16 and 8 actors for 1, 2, 4 and 8 sensors — and deliberately conservative past roughly eight sensors, where apertures stop seeing every signal and it rejects 4 actors on 16 sensors against a measured failure at 5. It has to be: surface contact does not spread to fill a chart (3 contacted surfaces against 49 active chunks after 768 ticks), so a run cannot demonstrate the worst case and a check calibrated on observed contact would pass configurations a differently-moving population would break. The proof is instead a unit test that forces every active chunk's surface into contact and drives the real perception and cognition steps at it. The cost is real and stated: `Area` at radius 2 or more no longer admits 8 actors on 2 sensors, and the harness's own `radius_4_area` case now runs with `material_surface_signals_enabled = false`, re-measured at 942 ms against the 916 ms recorded with surface signals on. `plans/observer-field-raster-map.md`, which proposes config-gated `Area` charts, will need fewer sensors or its own decision.
- Made `history_digest` incremental (`TODO-PERF-001`, `plans/performance-baseline-and-digest-cost.md` Wave 3). `RuntimeState::snapshot` runs on every tick and every observer poll, and it re-walked the entire causal trace store from tick 0 each time, so a run paid for its own history on every call — 46% of tick time in the first 64-tick batch of the smallest workload, 87% by tick 512. `CanonicalDigest` is a pure streaming accumulator, so the same sequence of writes reaches the same state whether performed in one pass or resumed across many, and `history_digest` writes the trace store first with only bounded, capped state after it. `RuntimeState` now carries a `HistoryDigestPrefix` holding the accumulator and how many events it has folded in; each call absorbs only what was committed since, copies the prefix, and writes the bounded tail into the copy. Three properties of `CausalTraceStore` make that sound, verified rather than assumed: `commit_batch` is its only `&mut self` method, it only pushes (no truncate, clear, pop, remove, drain or retain exists anywhere in the crate), and it never rewrites an earlier event's cause or effect offsets. The one field it does back-patch is `children`, appending to an already-committed parent — `history_digest` never reads it, and both the prefix type and the shared `write_trace_event` say so explicitly, because adding it would silently break the resume. No digest schema version change: `CURRENT_DIGEST_SCHEMA_VERSION` stays at 5 and the value is required to be bit-identical, which is why the load-bearing check is a differential oracle against a retained full-rescan implementation rather than the existing replay and locale suites — those compare two runs from the *same* implementation and would agree with each other even if the accumulator absorbed wrongly in a way that moved both. The oracle asserts equality at every one of 48 consecutive ticks (also asserting each tick committed events, so a degenerate run cannot pass vacuously), across repeated observer polls interleaved with ticks, and across snapshot export, import and resume — including the digest `assemble_envelope` writes into the snapshot header, since a wrong prefix would otherwise be recorded into every exported snapshot. Confirmed the oracle has teeth by injecting an off-by-one into the absorbed count: all three tests fail, and reverting restores them. No pinned digest value in any existing test needed re-pointing, which is itself evidence of bit-identity. Measured at the plan's own fixed workloads, 64 ticks: 147 ms to 22 ms after seven warm-up batches, 736 ms to 468 ms at `chunk_extent` 16, 942 ms to 550 ms at radius 4, and the run-length penalty between the zero-warm-up and seven-batch cases falls from 6.7x to 1.7x. The residual is `physical_state_digest`, whose own unbounded `thermal_receipts`/`thermal_conservation_receipts` growth this wave deliberately does not touch and which remains a named open follow-up.
- Made the "Benchmarks and Long Runs" CI job capture a benchmark number (`TODO-PERF-001`, `plans/performance-baseline-and-digest-cost.md` Wave 4). The job ran only `cargo test --release -- --ignored` and stored nothing, so the "stored, compared across commits, flagged on regression" requirements in `docs/performance/benchmarks.md` were unmet by any job despite its name. It now also runs the Wave 1 harness and uploads the output as an artifact named for the commit SHA. Capture only, deliberately: no threshold and no regression flag, because one chosen before any historical series exists would be a guess rather than a measurement — this makes cross-commit comparison possible without claiming to perform it, and `benchmarks.md` now states which of its four Reporting requirements that does and does not satisfy. The job can still fail on the harness's boundary sweep finding a configuration `RuntimeConfig::validate` accepted that then exceeded the cue cap at a tick, which is a soundness bug in the Wave 2 bound rather than a performance threshold; the artifact uploads regardless so the evidence survives the failure. Full three-mode run measured at 39 s locally after Wave 3, against the job's default 360-minute timeout.
- Closed `TODO-PERF-001` and carried its excluded work forward (`plans/performance-baseline-and-digest-cost.md` Wave 5). Every in-scope acceptance criterion is met — a checked-in statistical harness, both findings reproducible without throwaway instrumentation, the configuration-validation gap fixed at construction time, `history_digest` incremental and bit-identical, and per-commit CI capture — while reference-hardware runs, CI regression gating and any treatment of `physical_state_digest` had each been named Out of Scope before the work began, so no remaining wave could ever have cleared a Pending status. Rather than let that excluded work vanish into a closed entry, it becomes `TODO-PERF-002` (`physical_state_digest`'s unbounded `thermal_receipts`/`thermal_conservation_receipts` growth, now the largest single named per-tick cost at roughly 6.3 ms of a 13.0 ms case and 8.0 ms of a 22.4 ms case per 64 ticks, carrying the three candidate approaches and the constraint that any change to the digest's bytes needs an explicit schema bump) and `TODO-PERF-003` (regression flagging against an actual historical series, and a reference-hardware run). Consistency pass over every cross-document reference: `docs/roadmap/roadmap.md` still described the plan as "Draft, not-yet-accepted" with "no implementation has landed", `docs/simulation/long-run-experiments.md` and `docs/ontology/domain-coverage-matrix.md` carried stale status markers, and long-run-experiments had become self-contradictory — one paragraph calling both digests full-rescan, the next describing `history_digest` as incremental. Noted but deliberately not fixed as unrelated: both workflows pin `dtolnay/rust-toolchain` with a trailing `# 1.85.0` comment while passing no `toolchain` input, so the comment names a version CI does not actually use.
- Fixed the misleading `dtolnay/rust-toolchain` pin comment left open above, and corrected the diagnosis that named it — both the diagnosis in the entry above and the identical one in `plans/performance-baseline-and-digest-cost.md` were wrong about the mechanism. `dtolnay/rust-toolchain` does not read a `toolchain` input at all at the pinned commit: each version of that action lives on its own branch whose `action.yml` hardcodes the toolchain string directly (confirmed by diffing the pinned commit `8641a17e25bf5b40c118d48fe0f81e8655731839` against the action's upstream history), so omitting the input does not make it "resolve to current stable" as both prior notes claimed — it installs exactly Rust 1.85.0, the version that commit hardcodes, and always would regardless of `rust-toolchain.toml`. Checked what that meant for the actual build rather than assuming (`gh run view` on a recent green `main` run of the `rust` job): `rustup default 1.85.0` runs and takes effect, but every subsequent `cargo` invocation happens inside the checked-out repo, so rustup's own toolchain-file override reads `rust-toolchain.toml`, auto-installs 1.97.1 on the first `cargo fmt --check`, and every real compile and clippy check in the job already ran under 1.97.1 — there was no CI/local version skew to begin with. The actual defect was narrower: the pinned action installed and set default to a 1.85.0 toolchain that nothing in the job then used, wasting a toolchain download every run, while its trailing comment named the version actually discarded rather than the one actually compiling. Repointed both `.github/workflows/ci.yml` and `.github/workflows/benchmarks.yml` to commit `46511b1c83438f0dd37c02d843619ece5a4abb5b` (`dtolnay/rust-toolchain`'s `1.97.1` branch head), so the action installs the same toolchain `rust-toolchain.toml` was already forcing cargo to fetch, and its comment now names the version that runs.

- Began the **Causal History Storage** program (`plans/causal-history-storage.md`, `RFC-PERSIST-002`), which moves the complete causal and domain-evidence history out of `RuntimeState`. Todos 1-6 are in: storage-independent history records, reader traits and an evidence criticality/decoder registry in `causafera-core`; versioned frame and segment codecs, an append-only segment store with a transactional SQLite catalog and rebuildable indexes, group-commit and every-tick durability, immutable checkpoints and a history anchor in `causafera-persistence`; and in the runtime a tick transaction that clones only bounded state and stages a history transaction, hydrology, thermal and material-surface receipts emitted as canonical evidence records, bounded snapshots that carry a history anchor in place of the full trace section, and a frozen schema-8 baseline fixture. Verifying the whole workspace, which the earlier narrow-selector runs had not, found and fixed a tick-undo defect that silently dropped material-change samples and changed the simulation (per-tick output is again identical to the pre-change commit over 293 ticks in five configurations), a weakened bootstrap validation on full imports, thermal worlds older than 64 ticks that could not resume, quadratic history paging and staged-event lookup, and a frame bound (65,536 records) that a default nine-chunk hydrology tick exceeded; the bounds are now 524,288 records and 128 MiB (`TODO-PERSIST-005` tracks multi-frame ticks). Debug-build cost of a hydrology tick is still several times the in-memory baseline; release measurements are Todo 11. Todo 7 then made digest schema 9 real: the physical digest leaves out the bounded historical windows (thermal receipts and boundary records, the three material transition windows, the hydrology retained-batch ledgers), each of which is already a durable evidence record; the history digest is the history store's logical digest, a BLAKE3 fold of every causal and evidence record in stream order that a tick reads in constant time, with a cold rescan of the stored frames as its oracle; and the experiment digest also names the seed and a runtime recipe fingerprint. The legacy trace-section container now carries schema 8 only, a bounded snapshot verifies its header's recipe fingerprint and physical digest before a runtime exists, and a complete-trace import starts its own history lineage, so save/resume equivalence of the history digest is proven over a bounded snapshot and its owned history. `RFC-PERSIST-002` carries the field inventory, and a test holds it to the code. Todo 8 made the durable bundle the save and resume boundary: `Runtime::create_bundle` builds a world over a new directory (never over existing data) and saves tick zero before the first tick; `save_bundle` forces the pending group and publishes a checkpoint and a portable snapshot; `open_bundle` restores the latest checkpoint, re-executes and checks every durable tick after it against the stored frames, and reports the ticks a crash had flushed but not published, which the resumed run simulates again identically; the history now takes automatic checkpoints at the plan's thresholds. The CLI `save --path` creates a bundle directory, `resume --path` continues it, `run --history` retains a run's history, and `--durability every-tick` makes nothing reported as done losable; a legacy single-file snapshot is refused with a message naming `--migrate-to`, which itself waits for the migration proof of Todo 10. Todos 9-12 are not done.

- Completed causal-history Todo 10: schema-8 single-file snapshots now migrate through `resume --migrate-to` into a durable schema-9 bundle. The converter validates the exact legacy section and digest matrix, preserves the causal graph and available receipt payloads, publishes through a staging directory, and binds a versioned coverage proof to the catalog. Repeating the same conversion reopens the bundle without duplicating records; source mutation, a different destination lineage, missing or corrupt proof, and damaged referenced history fail closed. A process-exit matrix covers append, seal, checkpoint, and snapshot boundaries in both durability modes, including recovery of a verified interrupted seal. Legacy receipt schemas remain archival `ExplanationOnly` evidence; the proof marks gaps rather than claiming complete historical typed Explanation.

#### UI

- Completed the **Observer Locale Coverage** slice (`plans/observer-locale-coverage.md`, `TODO-UI-006`): the observer now presents itself in `en-US`, `ru-RU`, `zh-Hans`, `de-DE` and `es-ES` across all three layers that carry human language, not only the dictionary. English became the derived baseline — `Copy` is `typeof en`, so a key added to English is a compile error in the other four until translated — and the dictionary split into one module per locale. Widening `ObserverLocale` turned all 139 `Record<ObserverLocale, string>` literals in the claim descriptors, coverage register and lens catalogue into compile errors until complete, which is how the map legend and the Explanation schema labels were kept in step with the chrome. The authoritative Rust renderer widened from a two-variant enum to five, with format strings moved into `[&str; 5]` tables and named placeholders, and `ObserverLocale::parse` now resolving by primary subtag with the script deciding for Chinese. Traditional-script tags (`zh-Hant`, `zh-TW`, `zh-HK`, `zh-MO`) deliberately fall back to English rather than being answered with simplified text, on the same principle that forbids an invented reading. An explicit choice persists in `localStorage`, a first run follows `navigator.languages`, and anything unrecognised resolves to English; previously the session opened in Russian for every reader on every run. The language switcher became a single meridian cell whose options name themselves in their own language, plus one command-palette entry per locale. Fixed a live defect found on the way: the relief, elevation-range, roughness and contour lenses hard-coded `м` and `мм`, so an English session read metres labelled in Cyrillic. INV-007 coverage widened from one locale pair to the whole set, comparing per-tick digests across one runtime per locale and, in the Tauri session, the emitted payload bytes as well;
- Rebuilt the chart as a map rather than a grid of squares (`TODO-OBS-001`). Every received lattice is assembled into one field over the whole surveyed extent, and the tint, the relief shading, the contours and the hover readout are all readings of that one surface, so a gradient crossing a chunk boundary is drawn as one gradient. Interpolation between samples is Catmull-Rom, which passes through every measurement exactly and is clamped to the bracketing pair; contours refine a coarse lattice through the same interpolant before marching squares runs, so the line and the tint underneath it cannot disagree. Hillshading is Lambertian, computed in the presentation layer and applied only to fields whose gradient is a slope — mana intensity is not a height. The graticule stops ruling the sheet: over a drawn field the chunk lattice is stated by ticks at the intersections and only resolves into rules once a chunk is large enough that its boundary is a reading rather than a frame. The chart opens on the mana field, the one field the runtime maintains that is continuous across the extent; the terrain contour lens is promoted from `preview` to a measured trace of the elevation lattice and keeps the interpolation only as its fallback. Mana availability is derived from the received lattice edge rather than declared, so refining `chunk_extent` promotes those lenses with no change to the catalogue. Terrain contours are deliberately not a default overlay: `terrain_cells` derives elevation from chunk-local coordinates only, so every chunk repeats the same diagonal ridge and the chart carries a thirty-metre scarp on every boundary — measured at +13.1 m … +19.5 m against −13.5 m on the abutting edge, where the mean neighbour step inside a chunk is 1.6 m. The relief lens draws it and states that the step is world state rather than a seam in the drawing; the generation gap is recorded as `TODO-GEO-005`;
- Rewrote `tools/audit/validate-i18n.mjs` for that architecture. Key parity is now a compile error, so the tool checks what the compiler cannot see: placeholder parity, untranslated leakage against a per-key allowlist that states a reason, empty values, agreement between the four places that enumerate locales independently, and placeholder parity inside the Rust template tables — where `rustc` checks that an array holds five strings but nothing checks that `{name}` survives into all five. Verified against seeded regressions in both the TypeScript and Rust halves;
- Rebuilt the observer frontend as a five-area analytical instrument (Observatory, Survey, Flux, Assay, Instrument), replacing the Phase 26 three-view shell and its vanilla stylesheet;
- Introduced a design token system and component library implementing the midnight-cartography direction: chart-surface treatment, engraved typographic hierarchy, coordinate-lock selection, and hatched unsurveyed states;
- Introduced a six-hue signal palette in which each hue is reserved for one simulation quantity, generated in OKLCH and validated for lightness band, chroma floor, protanopia and deuteranopia separation, normal-vision separation, and contrast against the chart surface;
- Replaced the session hook with a session controller over a selector store, adding a feed demand registry so a closed panel produces no observer traffic (`docs/observer/backpressure.md`);
- Added canvas visualisation: a single-axis chart recorder with crosshair probing, a stacked chart profile of active chunks, and the material surface condition ladder with provenance markers;
- Added a capability register presenting every defined observable with its state and maturity, replacing silent omission of unavailable data;
- Added the Instrument exchange log reporting real transport byte counts, durations, and outcomes;
- Added a command palette and keyboard navigation across areas, transport, and the inspector dock;
- Rendered material surface gate deltas, which the protocol previously delivered without a consumer;
- Added a development-only replay channel and a render smoke check driven by captured real protocol bytes (`cargo run -p causafera-observer --example capture_replay`), giving the frontend its first automated verification; both are excluded from production builds and marked in the interface (`INV-039`);
- Recorded the observer projections the frontend is waiting on (`docs/ui/observer-projection-gaps.md`);
- Reworked the visual system into a black outline atlas: an SVG terra incognita chart sheet beneath the application (coastlines, water lining, contour rings, graticule, rhumb lines, soundings, compass rose, and survey-dashed coasts where the survey was never closed), generated from fixed sums of sinusoids so it is identical in every session and cannot be mistaken for data;
- Removed glow, glass, gradient and rounded-corner treatments from the interface chrome; plates are hairline-framed regions of the sheet with registration ticks, charts use dotted grids and engraved hatching instead of gradient washes;
- Reserved hue entirely for measured quantities: the chrome is monochrome ink, so a coloured mark always denotes a simulation quantity. Selection, activity and focus are drawn rather than lit;
- Added the chart instrument: a pannable, zoomable canvas map of one chart's chunk lattice with viewport culling, three levels of detail, spatial selection down to the 32³ cell lattice, and unsurveyed hatching beyond the received extent;
- Added an extensible analytical lens architecture (`apps/observer/src/map`) in which a lens supplies fields, proportional symbols, cell marks, vectors and isolines, and the renderer knows nothing about any domain — connecting a future domain is a catalogue entry, not a renderer change;
- Declared lens availability as part of the contract: observed, partial, preview and awaiting are drawn differently, and an awaiting lens renders the chart as unsurveyed while naming the read model it needs;
- Isolated observer-side constructions in `src/map/preview.ts` (inverse-distance interpolation with marching-squares isolines, neighbour-difference vectors), clipped to the charted extent so a construction never paints knowledge over unsurveyed ground;
- Replaced the Survey area with the Chart area, folding the chart profile and chunk register beneath the map as supporting reads of the same selection;
- Documented the lens contract and its promotion recipe (`docs/ui/map-lenses.md`);
- Rebuilt the meridian bar as one strip of equal-height cells divided by hairlines, with a single standard control shape throughout the chrome, a one-line digest run, and no connection word while the link is simply working;
- Gave both side panels identical behaviour: one standard collapse control that stays visible when collapsed, and a drag handle for width;
- Moved hover explanations into a portal so a panel with clipping can no longer cut one in half;
- Stopped the desktop launcher from disabling compositing and forcing software GL by default, which made the shell markedly slower than the same build in a browser; the narrow XWayland and DMABUF workaround remains, and the heavy profile is available through `CAUSAFERA_SOFTWARE_RENDER=1`;
- Painted the chart sheet once into a bitmap instead of keeping roughly a hundred masked vector paths and a filtered noise layer live beneath a translucent scrolling workspace;
- Bounded repaint to the scrolling regions with `contain: paint`, and stopped republishing map hover readings that had not changed;
- Fixed the Instrument exchange log inflating the reported cost of a raster frame. `refreshRasters` issues a frame's per-chunk `observer_field_raster` calls together (`Promise.all`), but they still serialise on the Tauri session mutex, so each call's own `durationMs` already carries the queueing wait for every call ahead of it. `recordExchange`'s fold summed those durations across the frame, counting the shared wait once per call and inflating the logged cost roughly with the square of the batch size instead of reporting it. The fold now reports the batch's wall-clock span — first call's start to the folding call's finish — recovered from the already-folded entry's `at` and `durationMs` rather than re-accumulated, so the instrument reads the wire's real behaviour before any batching of the nine per-frame calls is considered;
- Stopped every observer command answering across the Tauri bridge as a `Vec<u8>` return, which Tauri serialises as a JSON array of numbers — four times the wire bytes for the 3.3 KB terrain raster, encoded and decoded as JSON on every call in both directions. Commands now answer with `tauri::ipc::Response`, which carries the same bytes raw; confirmed against a real desktop session that the JS side receives an `ArrayBuffer` rather than a number array, and `apps/observer/src/observer/transport.ts` decodes it directly instead of falling through to `Uint8Array.from`. Measured against the corrected exchange log above (`TODO-OBS-002`): at today's payload sizes (113 B to ~3.4 KB) this does not move per-call duration, which is dominated by fixed per-call overhead rather than serialisation cost — the fix removes a real inefficiency without yet being the bottleneck, and matters more once payloads grow, including under a future batched `FieldRaster` query (`TODO-OBS-002`, not implemented here — spans the wire protocol, the runtime and both frontend transports, so it is recorded rather than done in this change).
- Closed `TODO-THERMAL-006` (`plans/thermal-conservation-aggregate-validation.md`): `RuntimeState::import_snapshot` now cross-validates every `ThermalConservationReceipt`'s aggregate literals (`total_cell_energy_before/after`, `total_reservoir_budget_before/after`, `total_material_retained_before/after`) against checked `i128` sums of the actual imported field energies, reservoir budgets, and material surface retained energies. The validation enforces identities I1–I6 (including the new I2 cell-delta-with-injection, I3 material flux, I5 batch chain, and I6 terminal anchor against materialized state) and rejects untouched-cell tampering that previously went undetected. No encoded byte changed, no section-major bump, and no digest-schema bump: `THERMAL_SECTION_MAJOR` stays 2, `MATERIAL_SURFACE_SECTION_MAJOR` stays 3, and `CURRENT_DIGEST_SCHEMA_VERSION` stays 6. The same statistical harness on an AMD Ryzen 9 7950X3D measured the `production_loop_config(2026)` snapshot (36 batches, 27 cells, 668 transfer receipts) before and after the validator: mean import time `1052697.1 ns` → `955733.4 ns` (`-9.21%`), median `942363 ns` → `949907 ns` (`+0.80%`), with sample standard deviations `177317.4 ns` and `24939.0 ns`; no performance pass/fail claim is made because no regression threshold was defined. A uniform aggregate offset alone is rejected by I6. The remaining limitation requires a coordinated `+Δ` shift to the materialized final field and every batch's cell totals; the bootstrap total `C_1^-` has no independent persisted anchor, so that coordinated forgery remains inside the `SECURITY.md` pre-alpha untrusted-snapshot carve-out.

- Bound the six-stage production bootstrap to the canonical historical DAG/receipt contract (`plans/production-bootstrap-receipt-closure.md`, advancing `TODO-RUNTIME-001`, `TODO-OBSERVER-003`, `TODO-EXPLAIN-003`). The runtime executed six real causal stages while `causafera-world` validated canonical receipts that nothing produced, and `RuntimeState::export_snapshot` wrote `bootstrap.receipts: Vec::new()` — the record the persistence format existed to carry was empty in every snapshot ever taken. The runtime-local plan type is renamed `RuntimeBootstrapRecipe` and now wraps one `causafera_world::HistoricalBootstrapPlan` rather than duplicating its name; the canonical spans `[0,1]`..`[5,6]` are a bootstrap **ordering** timeline and do not advance `advanced_through`, which is asserted rather than assumed. Each stage closes with exactly one terminal receipt whose completion event is authoritative, not metadata: its effect transitions that stage's bounded result state from an absent sentinel to a fingerprint computed over what the stage committed, so an empty stage — no population, no promotions, no material activity — still produces a receipt anchored to a real committed effect. What a stage committed is read back from the trace store rather than taken from the adapter's return value, which is how the actor-promotion stage's under-reporting was found: it commits an actor transition and an aggregate transition per promotion and reported only the second, so half its own ancestry would have been missing from its receipt. **Three consumer-visible breaks**: `CURRENT_DIGEST_SCHEMA_VERSION` 6→7 (the record is now `physical_state_digest` input and the completions are new `history_digest` events), population/bootstrap section major 1→2 (the payload changed from two fields per receipt to the complete plan, per-stage result state, and receipts; major 1 carries no plan and no result, so it cannot be validated and is rejected rather than defaulted), and runtime-recipe major 5→6. That third one is a defect this plan discovered rather than introduced: `active_chunk_shape` was never written to the recipe section, so an `Area` chart resumed as a `Line` chart — the state sections restored all nine chunks while the restored configuration described three, and nothing compared the two. It only surfaced because import now re-derives the plan from the persisted configuration and requires an exact match, which is also what makes a forged target, seed, parameter fingerprint or plan identity fail closed. Import further requires every completion trace to exist and to carry the effect it claims, and at bootstrap time requires the configured population to be conserved across aggregates and promoted actors and every promoted actor's ancestry to be a trace the actor-promotion receipt named — both scoped to a store that ends at the last stage completion, because from the first tick the population lifecycle legitimately moves those numbers. That scope is decided by the store's shape rather than by `advanced_through`, which arrives from the snapshot; the clock and the store pin each other, so neither a trailing event with the clock at zero nor a moved clock over a bootstrap-only store is accepted. Checks that do not depend on that scope — surfaces covering the active chunks, actor objects covering the actors, the aggregate actor pool naming live actors, and the living population equalling the bootstrap population plus births minus deaths — run on every import at every simulation time. Observer and Explanation get bounded read models: at most six receipt summaries on the existing runtime summary through additive wire fields 28+ (so `OBSERVER_PROTOCOL_V1` is unchanged and a payload written before them still decodes, reporting schema version 0 for "no evidence in this payload" rather than an empty record), and typed claim schemas 18/19 for completeness and canonical window, falling back to the existing unknown state at zero confidence when the record is incomplete. Neither renders a process name, and neither reports a fingerprint as a numeric value. `fixture_actors`/`fixture_sensors` are removed — no production caller, no test needed them — and a source audit scanning every production `.rs` under `crates/` and `apps/` with comments stripped keeps that true; it asserts it actually walked the tree and was confirmed to fail on an injected `fn demo_` before being reverted. The audit is not the positive claim on its own: that comes from headless `Runtime::new`, a bare seed, a resumed snapshot, the observer session and its reset, and the lab experiment runner all producing the same canonical record for one configuration, and from resume importing the record rather than re-bootstrapping on top of it. Bounded measurement at the accepted envelope only (nine active chunks, population 512, eight promoted actors, one sensor each; AMD Ryzen 9 7950X3D, `rustc 1.97.1`, release), following the repository's own methodology after a later audit found it did not — four warm-up repetitions, twenty measured repetitions per distribution, control and counterpart interleaved, every raw sample retained: bootstrap median 3.11–3.15 ms (stddev 41–131 µs), import median 0.191–0.193 ms including validation (stddev 2.5–8.3 µs), complete snapshot envelope 177 071 bytes of which the record is 1 676, 53 bootstrap provenance events, observer summary 436 bytes, and observer encoding overhead **a few hundred nanoseconds per poll, roughly 3%** (265–290 ns and 2.8–2.9% in the latest three runs, 300–350 ns and 3–4% in an earlier set; the run-to-run spread is wider than either range suggests). Import cost did not measurably rise across two further rounds of added validation. That last figure was reported as unresolvable through three earlier passes, which turned out to be a property of measuring the control and its counterpart as two sequential blocks rather than of the system: interleaved at twenty samples the control's spread collapses to tens of nanoseconds and the distributions separate, in the cleanest run without overlapping at all. The pinned thermal-conservation neutrality digests were re-recorded for schema 7 with the reason stated rather than relaxed to a self-comparison. An independent audit then found two real defects, both reproduced before being fixed: import accepted a snapshot that rewrote the completion's effect, the receipt's result and the materialized stage result *together* — every pairwise check agrees on a coherent forgery — and it only required a completion's causes to *contain* the receipt's causes, so every stage-effect trace could be stripped from a completion while the record still validated, defeating the one thing terminal receipts exist to prevent. Import now re-derives each stage's committed window from the trace store (append-only, and bootstrap precedes the first tick, so the completions partition its prefix), recomputes every result from what the store says the stage committed, and requires each completion's causes to equal exactly its stage effects plus its predecessor; getting past that requires forging every stage effect's payload, which is a different self-consistent history rather than a false account of this one. The same audit found the observer decoders reading wire fields 28-35 individually, so a payload with only the schema field decoded to a zero-filled record, an unknown schema version passed as version 1, `complete`/`stage_count`/receipt count were never cross-checked, repeated scalars took the last value, and receipts arriving without field 28 were parsed and then dropped; the group is now atomic and rule-identical in Rust and TypeScript. A second audit found three more, all real. `chunk_extent` and `sensor_count` reached no stage parameter fingerprint, and because neither appears in the per-object committed effects either, stages 1, 4 and 6 produced *identical result fingerprints* across configurations differing in them — falsifying this plan's own criterion that different stage output moves the result. Both now live on their stage structs and feed the fingerprints. The canonical stage seed RFC-HIST-001 requires every stage to receive was never handed to adapters, only exposed as an unused accessor; the trait now passes it, and all six ignore it because no current stage has stage-local variation, the signature being the point. And receipt fields 1..=4 still allowed duplicates with last-value-wins and skipped a known field on the wrong wire type while the group enclosing them was strict; both decoders now reject each. Digest schema stays 7 and population/bootstrap major stays 2 even though the plan identity and every stage result moved, because both were introduced on this branch and `main` still carries schema 6 and major 1 — bumping again would version a contract nothing outside this branch has seen. A third audit found five more: the Rust and TypeScript decoders disagreed on validity, because Rust bounds `configured_promotion_limit` to 32 bits while TypeScript widened it with `Number()`, which neither rejects nor saturates — the bound now applies to the bigint before widening, and schema version and stage count are compared as bigints too; `sensor_count` was still declared and fingerprinted without being passed to `promote_actor_from_aggregate`, so the parameter described a promotion it did not parameterize, and the regression test now asserts promoted actors actually carry that many apertures; a summary with every scalar on the wrong wire type fell through to the absent schema, reporting "this reader predates the summary" about a peer that tried to send one, so known fields 28..=35 on the wrong wire type now fail closed in both decoders as the nested receipt already did; `encoded_snapshot_bytes` summed payload sections while the two benchmarks beside it measure the complete envelope, so the figure was not comparable and understated a file on disk — it now measures the whole envelope and the numbers above are re-measured; and the plan's Progress carried no rows for the audit commits. A fourth audit found four more: TypeScript accepted wire field 35 on a varint wire because the generic varint branch ran before the bootstrap wire-type guard, storing it as a scalar and then dropping it silently while Rust rejected it; neither decoder checked the tenth byte of a varint, so Rust truncated `0x02 << 63` to zero while TypeScript's bigint kept 2⁶⁴ and rejected it — one decoder silently reinterpreting what the other refuses; the bootstrap benchmark did not follow `docs/performance/benchmarks.md`'s own requirement for warm-up, mean/median/stddev and raw samples; and `docs/performance/benchmarks.md` still described `TODO-PERF-001` as open in three places after the backlog had closed it and carried its remainder to `TODO-PERF-003`. A fifth audit found one fail-open and closed the last recorded gap. `advanced_through` arrives from the snapshot and is the *only* gate on the bootstrap-time population and ancestry checks, and nothing cross-checked it against `recipe.completed_time` — which `export_snapshot` writes from it, so they agree in every honest snapshot. A snapshot presenting as bootstrap-time while claiming to have advanced therefore skipped both guards: reproduced by deleting 100 residents and erasing every promoted actor's ancestry, after which import succeeded and the observer served a summary reporting six complete stages and a configured population of 512 over a state holding 412. Import now requires the two clocks to agree. Three more shared-`Cursor` divergences were closed in the same pass — TypeScript accepted protobuf wire type 5 and an unbounded field number where Rust rejects both, and Rust defaulted fields 13..22 that TypeScript requires — and the plan's §3 promise to "verify target chunks are active" became a real check rather than a property holding incidentally through thermal and duplicate validation. The recorded reason for having no TypeScript adversarial tests turned out to be checkably wrong (`node tools/audit/run-source-tests.mjs` is a JavaScript test runner, and it is in `AGENTS.md`'s validation suite), so the gap is closed rather than re-justified: `tools/audit/test-observer-bootstrap-decoder.mjs` compiles the real module and runs adversarial vectors through it — seventeen `node --test` cases at first, twenty-one now — confirmed to have teeth by reverting three parity guards and observing exactly three failures. A sixth audit found the bootstrap-time gate itself fail-open: `advanced_through` alone decided whether the domain checks ran and it arrives from the snapshot, so the gate moved to the store's shape with the clock as a mutual pin; population conservation gained a promotion-count equality, because the single sum is satisfiable by deleting every actor and inflating an aggregate by the same number; aggregates must sit in active chunks, `actor_ancestry` must cover exactly the actor set, material surfaces must cover the active chunks, reservoir budget and target are recomputed from the stage-six window, and the trace store's identifier counters may no longer be rolled back. One of this plan's own tests was vacuous — it tripped thermal validation before reaching the guard it named — which was traced to a `rejects()` helper accepting any error and is now an exact-message assertion at every call site. A seventh audit found that **one appended event disabled every bootstrap-time domain check**: validation returned `Ok` as soon as the store held anything past the last completion, so a snapshot could append one junk event, claim to have advanced, and gut the population, the actor set, the material surfaces and a reservoir budget together; the scope-independent checks now run unconditionally. `next_actor_id` could be rolled back — the same defect as the closed trace-counter rollback, on the one counter that fix did not cover, making the next promotion replace a live actor so residents disappear with no death event — and the trace store accepted two shapes the commit path forbids, events with no effects and times that are not non-decreasing, which is what made the forged trailing event cheap. Two of that audit's own suggestions were verified wrong before being rejected: exact surface equality would have been a false rejection because thermal transfers create further surfaces during a run, and a proposed reservoir clause is unreachable because import already resolves every reservoir against its thermal field. A guard with no test (aggregate ancestry) gained one, a test named for a guard it never reached was renamed, and the false-rejection axis became a permanent test that sweeps the configuration space at bootstrap and after advancement through direct import, an envelope round trip, and an export-resume-export chain. An eighth audit, narrowed to what the seventh actually changed, closed two fields that silently overrode what they are derived from — `actor_action_bounds` against `config.action_bounds`, and `ResolutionPolicy` against the compiled constant it is built from — and found both varint-bound tests weaker than they read: the Node counterpart had no teeth at all, appending the over-wide varint to a summary with no bootstrap group so the partial-group check rejected it whatever the bound did, and the Rust test asserted only the absence of a rejection where a bound at the wrong shift also satisfies that; both now pin what they claim. It also showed the seventh round's living-population identity is satisfiable by moving its own counters, with the trace store left byte-identical — an attempted fix anchoring each aggregate to its last committed effect was reverted rather than shipped, because `fingerprint_population_aggregate` mixes count, births, deaths and material flow while material flow is transitioned under a different property, so it falsely rejected honest state; the negative control added in the seventh round is what caught it. Three findings remain deliberately not acted on and recorded rather than closed: snapshot import trusting persisted values it could re-derive — terrain, bootstrap-time thermal energy, mana intensity, actor object values, reservoir schedules, active-chunk and resolution state, the per-domain clocks, the surface transition histories, and subjective cognition, each reproduced and each laundering into a clean re-export — is opened as `TODO-PERSIST-004` rather than ground down a few fields per round inside a plan about bootstrap receipts; the payload-wide byte limit on the runtime summary is pre-existing and bounded at the query layer, and a systematic parity audit — 156 hand-built vectors plus 6,300 mutation-fuzz vectors across all seven shared decoders — found the runtime summary and its bootstrap group in parity with zero divergences but six pre-existing root causes of divergence in the *other* shared decoders (world chunk snapshot, query/connect response, stream envelope, field raster, Explanation IR), which are outside this plan's surface and are recorded with that evidence as `TODO-OBS-003`. Six stages is the complete implementation surface: no geology, climate, ecology, language, settlement, institution, or economy synthesis, and `TODO-DEPTH-001`/`TODO-HIST-001` are untouched.

#### DOCS

- Added `GOVERNANCE.md` as the authoritative governance document: Causafera is an independent, author-led, maintainer-governed FOSS project whose canonical repository is directed by the natural person who controlled GitHub user ID `281476371` on 27 July 2026, then using the login `Sir-Starch`, not by community consensus, contributor vote, or influence proportional to contribution size. The account is an evidentiary anchor to a fixed date rather than a transferable token, matching `CLA.md`: a username change, a released login, a repository move, or later control of the account by sale, transfer, or compromise conveys no authority. Contributing does not automatically create governance rights; authority exists only where the maintainer has explicitly delegated it, and such delegation is scoped, revocable, and never accumulated through continued contribution. Technically valid work may be declined for vision fit, and design disagreements are legitimately explored through forks. The document also records why the engine must stay FOSS — independent inspection, reproducibility, verification of causal traces and assumptions, adaptation, and the avoidance of unverifiable "trust the author" claims — while separating source availability from validation, which comes from deterministic replay, tests, provenance, documented assumptions, and reproducible experiments. Six concepts are held apart deliberately: public FOSS licensing, governance authority, copyright ownership, CLA-granted rights, commercial licensing, and scientific or technical validation;
- Released CLA version 1.1. The document deliberately carries **no operational status** and uses **absolute links**: it is the text contributors sign, it must read identically before and after the acceptance service is configured, and it is published to a Gist where relative links would be dead. A status banner would have forced an edit the moment the service went live, breaking the Gist's byte-identity and requiring everyone to re-accept a CLA they had just accepted; contribution status therefore lives only in `CONTRIBUTING.md`, `README.md`, `docs/legal/cla-service-setup.md`, and the pull request template. Anchored the Project Maintainer to the natural person who controlled GitHub user ID `281476371` on the effective date, so that renaming the account, releasing the `Sir-Starch` login, moving the repository, or acquiring the account by sale, transfer, or compromise conveys no rights, and transfer requires a separate written assignment; the legal name remains unpublished. Scoped the copyright grant to Contributions submitted through the authenticated identity covered by an acceptance, until that acceptance is terminated or a later revision is required for new Contributions — replacing a blanket grant over "all present and future Contributions" that contradicted both the termination clause and versioned re-acceptance; grants over already-submitted Contributions remain perpetual and irrevocable. Narrowed "Contribution" to material intentionally submitted for inclusion through a pull request, a commit or patch, or an explicitly designated channel, so issue comments, bug reports, feature requests, and design discussion are no longer swept into the licence grant. Directed the patent grant to the Project Maintainer and recipients of the Project rather than to "the Project", which is defined as a codebase and cannot hold rights or perform legal acts, keeping the contribution-scoped grant and defensive termination intact; applied the same correction wherever the Project was made an actor — retaining acceptance records, publishing updated versions, maintaining attribution, receiving termination notice, designating contribution channels, and being party to the agreement. Aligned the Public Project License definition with the repository's functional/non-functional split. Replaced the availability condition with a per-release licensing commitment: every public release containing an accepted contribution licenses it under the applicable public licence and that licence cannot later be revoked, while explicitly creating no obligation to host files, retain contributions in future versions, or maintain the project indefinitely. Aligned the acceptance-record fields with what a hosted CLA service actually exports — authenticated GitHub identity with numeric user ID where available, repository, accepted document revision, timestamp — with pull-request association established through the service comment, GitHub history, or a private register. Stopped the section 6 disclaimer from negating section 5: the "AS IS" disclaimer and the liability limitation are now expressly subject to the representations the contributor makes about originality and third-party rights, `NON-INFRINGEMENT` is no longer disclaimed since section 5 promises it, and the limitation does not reach fraud, wilful misconduct, or breach of those representations — a document that both warrants provenance and disclaims all warranties warrants nothing. Added section 13 confirming that the CLA grants no governance rights and transfers no copyright;
- Replaced the blanket prohibition on external code and documentation contributions with a CLA-gated policy: external contributions may be merged after CLA acceptance, the required checks, and maintainer approval. `CONTRIBUTING.md` documents the eight-step flow from open TODO through CLA acceptance to merge;
- Documented that AI coding agents are explicitly permitted, including handing an open TODO to an agent, while the human contributor remains accountable for understanding the change, reviewing the complete diff, running and honestly reporting validation, holding the right to submit the work, correcting hallucinated or unrelated changes, and complying with the architecture, determinism, provenance, and documentation requirements. Unreviewed generated diffs are closed rather than iterated on;
- Added `docs/legal/cla-service-setup.md`, a maintainer checklist for the manual work required outside the repository, written against the mechanism CLA Assistant actually uses: publishing the CLA as a public GitHub Gist and recording its specific revision hash for the maintainer's audit trail, verifying the Gist and repository copies are identical, linking `Sir-Starch/Causafera` to that Gist — the service follows the Gist rather than a hand-picked revision, so there is no per-revision configuration to maintain — requiring the status check on `main`, handling automation accounts such as Dependabot, exporting and privately retaining acceptance records with a private PR-association register, and publishing a material CLA change as a new Gist revision so the service detects it and re-asks earlier accepters. Professional legal review is not a prerequisite for any of it — the checklist notes only that it is worth considering before material commercial licensing agreements, substantial corporate contributions, rights assignment, or relying on the CLA in a dispute;
- Added contributor confirmations to the pull request template covering diff review including AI-assisted changes, the right to submit, honest validation reporting, and CLA acceptance as a merge precondition, without duplicating the CLA text;
- Described Causafera consistently as an author-led free and open-source simulation engine across `README.md`, `CONTRIBUTING.md`, `SUPPORT.md`, and `docs/development/contributing.md`, and removed the stale "personal hobby" and "contributions not accepted" wording; added a terminology note to `CODE_OF_CONDUCT.md` clarifying that the Contributor Covenant's "community leaders" describes moderation rather than project governance;
- Brought the CLA acceptance workflow into service and closed `TODO-LEGAL-001`. CLA 1.1 is published as public Gist `eb32d78ea648f989831f7aa0a3bac81c` at revision `7c6daa72020318c47d14bca27655097cce236d6b`, byte-identical to `CLA.md` (15587 bytes, SHA-256 `d32a10df…`, blob `3c896929…`); CLA Assistant is linked to `Sir-Starch/Causafera` against that Gist's `CLA.md`, with Shared Gist disabled and no minimum file-count or line-count exemption. Acceptance was verified end to end: the `license/cla` check reports pending for an unsigned contributor and moves to passing on acceptance without a further push. `license/cla` is now a **required status check on `main`** in the `Protect main` ruleset, alongside `rust` and `ui`, with strict up-to-date branches, branch-deletion and non-fast-forward protection preserved and no bypass actors — so an unsigned contribution cannot be merged. The maintainer and non-signing automation accounts are exempt through CLA Assistant's own allowlist, the narrowest available mechanism: it suppresses the signature request for named accounts and changes nothing else, leaving `rust`, `ui`, and CLA enforcement fully intact for every other contributor. A repository-admin ruleset bypass was deliberately not used, since it would have bypassed the build and test gates as well. External contributions may now be merged after CLA acceptance, required checks, and maintainer approval; opening a pull request still does not by itself accept the CLA;
- Closed the "is a chunk a material?" ambiguity in the local-detail contract. `spatial-hierarchy.md`'s `Spatial Chunk` definition guessed a physical size ("candidate: 1 km²") and listed hydrology and ecology as chunk-resident state; neither claim has code backing — `CHUNK_SIZE` (`crates/causafera-types/src/coords.rs`) is a dimensionless lattice-cell count with no metre-per-cell constant anywhere in the workspace, and hydrology/ecology remain M0 documentation-only per the coverage matrix. Rewrote the section to state the chunk as an addressing/storage/computation/causal-resolution unit and cite the independent resolutions that already coexist inside one chunk today: a `CHUNK_SIZE × CHUNK_SIZE` terrain height field alongside a separately configured mana `chunk_extent` volume. Extended INV-043 with a "not a material or physically indivisible cell, no privileged metric scale" clause and INV-037 with an "independent per-aspect resolution inside one chunk" clause, rather than adding a new invariant number. Tightened `coordinates.md`'s local-frame section to state that a `LocalMetricFrame` (parcel/structure/interior/body/object) is bounded only by its own `maximum_offset_mm`, independent of `CHUNK_SIZE` or the mana lattice, and added the same cross-reference to `buildings.md`'s interior-spaces section and `parcels.md`'s own record description. Added a one-line disclaimer to `terrain.md`'s Level of Detail ladder that it describes terrain's own resolution and does not bound other domain aspects. Extended RFC-RES-001's no-synthesis rule from individuals to objects and structures, matching INV-039. Recorded `TODO-WORLD-003`, a bounded future validation slice (one chunk, one parcel, one structure, several interiors, real local coordinates, thermal/mana interaction, persistence, provenance, one additive observer projection) that explicitly excludes city generation, indoor physics, and a general promotion/demotion system. Nothing here changes `CHUNK_SIZE`, production code, persistence, the observer protocol, or current Detailed Development priority — `docs/roadmap/roadmap.md` records the slice as scoped but not scheduled;
- Closed `TODO-THERMAL-002`, giving a material surface's retained thermal energy a physically meaningful response to thermal exposure: a bounded, conserved exchange with its co-located `ThermalField` cell, a third conserved bucket alongside cells and reservoirs. The exchange runs inside the same atomic Physics-phase batch that already diffuses cell-to-cell energy, using the identical signed-flux formula as face diffusion; the coefficient bound widened from `6 * transfer_fraction <= scale` to `6 * transfer_fraction + material_exchange_fraction <= scale` so a cell cannot go negative even with all seven simultaneous outflows realized in one tick, and headroom capping applies only to the heating direction. No new scheduler `System` was registered and no RNG stream was added — confirmed via `causafera-core/src/scheduler.rs` that RNG stream keys derive from registration order, a namespace distinct from the `*_SYSTEM_ID` constants used only for `EventProposalKey` ordering, which is what makes the additive integration correct rather than merely convenient. **Two consumer-visible breaks**: `CURRENT_DIGEST_SCHEMA_VERSION` moved 5→6 (a material surface's retained energy and its trace anchor are now digest inputs), and the observer world snapshot's `material_surface_delta_schema_version` moved 3→4 (a new `MaterialSurfaceThermalDelta` list shares that version field with the existing condition/gate deltas, since all three address the same `MaterialSurfaceId` family). Persistence extends the existing signed-flux receipt equation to include the material term, so a coordinated forgery is rejected in any batch, not only the latest. Added Explanation claim schema 17 (`MATERIAL_SURFACE_THERMAL_EXCHANGE_SCHEMA`), answered by a standalone query rather than folded into the existing condition/mana loop explanation, because thermal exchange runs independent of contact and folding in would have made a thermally-active-but-never-touched surface unexplainable; an unknown surface ID is rejected as invalid, while a real surface with no recorded exchange yet answers `Unknown` rather than erroring. Production defaults (`transfer_fraction = 128`, `material_exchange_fraction = 64`, `material_thermal_capacity = 1024`) are a foundation-phase choice for observability of the new coupling, not a tuned physical constant. Per-tick performance cost was not benchmarked in this tranche; the material record adds a small, bounded per-cell increment to `TODO-PERF-002`/`TODO-PERF-003`'s already-named unbounded thermal-receipt growth, which this closure does not resolve. Opened `TODO-THERMAL-007` (expansion/damage/phase-change response to retained heat) and `TODO-THERMAL-008` (heterogeneous per-material thermal properties from `causafera_types::Material`) as explicit follow-ups this tranche deliberately left out of scope. See `plans/thermal-material-surface-coupling.md` for the full design, Decision log, and verification mapping;
- Made agent guidance and planning documentation tool-neutral and canonical across `AGENTS.md`, `CLAUDE.md`, and `PLANS.md`: established an explicit source-authority order, replaced tool-specific orchestration and code-discovery requirements with neutral practices, structured `PLANS.md` into a clear index separating active work from completed implementation records, and kept Foundation Era phases as historical provenance rather than current guidance;

- Completed the causal-history storage plan's structural and exact-replay gates under the 2026-10-13 no-long-tests instruction: schema-9 bundles keep complete canonical causal/evidence history in cold storage, snapshots use a bounded history anchor, replay and save/resume agree at tested frontiers, and the 100-tick wet nine-chunk world reopened with exact digests. The 1,000-tick wet run was not executed. Its practical throughput is an open `TODO-PERF-004`: the 100 ticks took 531.94 s and reopen took 567.27 s with an approximately 8.3 GiB bundle. `TODO-HYDRO-002` closes only the old retained-history export ceiling, and `TODO-PERF-002` closes the unbounded receipt contribution to the schema-9 physical digest; see `docs/performance/benchmarks.md`.

## Categories

- **ARCH** - Architecture
- **ONTO** - Ontology
- **CORE** - Core simulation
- **WORLD** - World generation
- **BIO** - Biology
- **COG** - Cognition
- **LANG** - Language
- **EPI** - Epistemics
- **MANA** - Mana
- **ISEKAI** - Isekai
- **META** - Metaphysics
- **EXPLAIN** - Explanation Engine
- **OBSERVER** - Observer layer
- **UI** - User interface
- **PERF** - Performance
- **FIX** - Bug fixes
- **DOCS** - Documentation
