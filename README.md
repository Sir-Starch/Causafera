<div align="center">

<h1 id="causafera">Causafera</h1>

<p><strong>A deterministic causal simulation engine for persistent fantasy worlds.</strong></p>

<p>
  Causafera models how physical processes, bounded subjective agents, language, institutions,<br>
  history, and an information-sensitive mana field interact to produce traceable outcomes.
</p>

<p>
  <a href="docs/index.md"><strong>Documentation</strong></a>
  ·
  <a href="docs/roadmap/roadmap.md"><strong>Roadmap</strong></a>
  ·
  <a href="CONTRIBUTING.md"><strong>Contributing</strong></a>
  ·
  <a href="GOVERNANCE.md"><strong>Governance</strong></a>
  ·
  <a href="SECURITY.md"><strong>Security</strong></a>
</p>

<p>
  <a href="docs/roadmap/roadmap.md">
    <img alt="Project status: experimental pre-alpha" src="https://img.shields.io/badge/status-experimental%20pre--alpha-E67E22?style=flat-square">
  </a>
  <a href="rust-toolchain.toml">
    <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024-000000?style=flat-square&amp;logo=rust&amp;logoColor=white">
  </a>
  <a href="https://v2.tauri.app/">
    <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&amp;logo=tauri&amp;logoColor=white">
  </a>
  <a href="LICENSE">
    <img alt="Software license: AGPL-3.0-only" src="https://img.shields.io/badge/software-AGPL--3.0--only-663399?style=flat-square">
  </a>
  <a href="LICENSE-CC-BY-SA-4.0">
    <img alt="Documentation license: CC BY-SA 4.0" src="https://img.shields.io/badge/docs-CC%20BY--SA%204.0-1769AA?style=flat-square&amp;logo=creativecommons&amp;logoColor=white">
  </a>
</p>

<sub>
  <a href="#the-observer">Observer</a> ·
  <a href="#overview">Overview</a> ·
  <a href="#causal-model">Causal model</a> ·
  <a href="#project-status">Status</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#validation">Validation</a> ·
  <a href="#repository-layout">Repository</a> ·
  <a href="#licenses">Licenses</a>
</sub>

</div>

> [!WARNING]
> **Causafera is experimental pre-alpha software.** This repository is source code, not a
> finished product, binary distribution, production service, playable game, or scientific-model
> release. The Foundation Era contracts and a bounded causal loop are implemented, but simulation
> depth remains uneven and many domains are incomplete.

## The observer

The desktop observer is a read-only instrument attached to a live deterministic runtime. Everything
below is real output at the seed and tick stated in the caption, not a mock-up. Each was
reproducible from that seed and tick at the commit it was taken from; the session configuration has
moved since, so reproducing them exactly now means checking out that commit rather than running the
current one.

> [!WARNING]
> **The observer is early, rough, and not the intended end state.** It is a working instrument
> rather than a designed product: it exists so the simulation can be inspected while it is being
> built, and it is built at whatever pace inspection demands.
>
> It also lags. The runtime is under active development and the observer is downstream of it, so
> a domain can be simulated for some time before anything on screen reads it, and a surface can
> describe a read model more narrowly than the runtime now offers. Expect the images below to go
> out of date faster than the text around them — a screenshot is a photograph of one commit, and
> this one moves. Treat them as evidence that the instrument runs, not as its current appearance.

> [!NOTE]
> **A real map of the world is not possible yet, and the lenses below are not the map.**
>
> The chart projects one chart at one containment layer, because chunk coordinates are
> chart-qualified lattice addresses and no seamless global surface exists to draw (INV-036). What
> it can honestly show today is a small block of surveyed chunks and a handful of measured fields
> over it, with everything beyond the received extent hatched as unsurveyed.
>
> The present lenses are a first, functional pass — enough to check that a field is there and
> behaving, not enough to be read as a world. A legible, properly cartographic map of the world is
> a much later stage, and it depends on simulation depth that does not exist yet rather than on
> drawing effort. Nothing in the current chart should be taken as a preview of how that will look.

<div align="center">

<img alt="The chart instrument drawing the mana field as a continuous surface across nine chunks, with measured isolines, a chunk-to-chunk gradient and population overlays" src="docs/media/observer-chart.png" width="820">

<sub><b>Chart</b> — the mana field drawn as one continuous surface across the surveyed extent, with
contours traced through the received lattice. Chunk boundaries carry ticks rather than rules,
because the field crosses them. Seed 2026, tick 20.</sub>

<br><br>

<img alt="The flux area showing derived rate recorders, a bounded surface condition ladder, the transition ledger and a rate register" src="docs/media/observer-flux.png" width="820">

<sub><b>Flux</b> — causal activity over the run: derived rates the observer computed between
received frames, the bounded surface condition ladder, and the transition ledger with its trace
anchors. Seed 2026, tick 404.</sub>

<br><br>

<img alt="The explanation area showing six typed claims with confidence, evidence traces and an overall assessment" src="docs/media/observer-explanation.png" width="820">

<sub><b>Explanation</b> — typed Explanation IR rendered from authoritative state: each claim carries
its confidence and its evidence traces, and a claim the observer could not support is marked
unknown rather than omitted. Seed 2026, tick 404.</sub>

</div>

## Overview

Causafera explores a specific question:

> Can a persistent world produce surprising social, linguistic, biological, geographic, and
> magic-like outcomes from lower-level causes while retaining enough provenance to explain what
> happened?

The intended setting is a coherent fantasy world rather than a generic real-world model. Magic,
cultures, languages, institutions, technologies, and history should arise through the same causal
framework instead of preset narrative rules or semantic shortcuts.

Rare **isekai arrivals**, individuals displaced from other worlds, are physical and historical
events within the simulation. They are not protagonists exempt from its rules. Memories and
outside knowledge do not automatically grant capabilities, technologies, authority, skills, or
immunity from local causality.

### At a glance

| Concern | Causafera's approach |
| --- | --- |
| World state | Persistent and observer-independent |
| Agents | Bounded perception, subjective scenes, fallible beliefs |
| Execution | Deterministic scheduling, explicit random streams, reproducible replay |
| Cross-domain effects | Physical and informational causal carriers, not semantic labels |
| Magic | An information-sensitive physical substrate responding to measurable structure |
| Explanation | Typed, evidence-bearing provenance downstream of authoritative state |
| Observation | Read-only derived tooling that cannot become simulation truth |

## Causal model

World state persists independently of any observer or inhabitant. Agents cannot read authoritative
state directly. They receive bounded physical signals and construct subjective scenes, memories,
concepts, beliefs, and causal hypotheses that may be incomplete or wrong.

Those interpretations influence behaviour. Repeated behaviour creates durable physical and
informational patterns, which feed back into later world state:

```text
persistent world state
    -> bounded physical access and perception
    -> subjective interpretation and causal hypotheses
    -> behaviour and repeated practices
    -> durable physical or informational patterns
    -> cross-domain effects, including mana response
    -> changed observations and future beliefs
```

Mana is an information-sensitive physical substrate. It responds to measurable recurrence,
timing, synchronization, geometry, frequency, and persistent structure, not to prayer, law,
professions, words, beliefs, classes, skills, or other semantic labels.

### Why causal depth matters

A shortcut such as "the blacksmith has Smithing 5, so the sword gets +2 quality" predetermines the
outcome through label vocabulary. Causafera replaces that pipeline with layered physical,
cognitive, and informational causation. Each domain owns its state and communicates through causal
carriers rather than labels.

This makes unexpected outcomes reconstructable. A provenance chain can trace an authoritative
change through perception, belief formation, behavioural decisions, material processes, and
geographic conditions to specific prior causes, including causes the agents themselves
misunderstood.

## Design principles

- **Persistent, observer-independent state.** The authoritative world exists and changes regardless
  of what agents or users know about it.
- **Bounded subjective perception.** Agents never receive Ground Truth identities or complete world
  state. Perception, subjective scene construction, and belief remain structurally separate.
- **Cross-domain causality.** Geography, biology, material processes, cognition, language, society,
  history, and mana exchange physical or informational causal carriers rather than semantic
  shortcuts.
- **Deterministic and reproducible execution.** Explicit random streams, stable proposal ordering,
  canonical state representations, and replay checks support reproducible experiments.
- **Causal provenance and explanation.** Significant authoritative changes retain traceable causes.
  The Explanation Engine renders typed, evidence-bearing interpretations without mutating the
  simulation.
- **Non-authoritative observation.** The observer protocol, desktop UI, classifications, locale,
  and visual presentation are read-only derived tooling and cannot become simulation truth.
- **Evidence before scale or emergence claims.** Digests prove equality or divergence, not physical
  distance. Performance and emergence claims require representative reproducible evidence.

The non-negotiable rules are defined in the
[architecture invariants](docs/architecture/invariants.md).

## Project status

The completed **Foundation Era (Phases 0–26)** provides minimum validated contracts and selected
executable paths. It does not represent mature simulation depth across every domain.

### Implemented foundations

- Rust 2024 workspace with deterministic scheduler phases and explicit random-stream rules.
- Append-only causal events and provenance.
- Canonical state digests, replay checks, and deterministic snapshot save/resume.
- Tauri 2 and React desktop observer consuming versioned Protocol Buffer data instead of direct
  runtime storage, presented in English, Russian, Simplified Chinese, German, and Spanish.
- Bounded contracts for physical space, geography, biology, perception, subjective scenes,
  cognition, language, practices, epistemics, social records, economy, city infrastructure,
  historical bootstrap, isekai transfer, and metaphysical experiments.
- Fixed-point mana field responding to non-semantic recurrence, synchronization, timing, and
  spatial pattern structure.
- Causal-resolution and long-run experiment infrastructure, Explanation IR, observer protocol,
  and bounded observer-overhead measurement.

These contracts establish architectural boundaries. Most domains do not yet represent deep
simulation. Current maturity levels are tracked in the
[domain coverage matrix](docs/ontology/domain-coverage-matrix.md).

### Major incomplete areas

- Durable geology, hydrology, climate, ecology, materials, energy, and multiscale geographic
  processes.
- Deeply integrated morphology, physiology, development, heredity, reproduction, disease,
  demography, and population conservation.
- Long-lived cognition, grounded learning, conversation, language diffusion, institutions,
  production, maintenance, governance, and historical synthesis.
- Validated cross-domain mana effects over representative physical carriers.
- Production bootstrap paths free of fixture or demonstration construction.
- Domain-valid recovery metrics, counterfactuals, causal queries, uncertainty reporting, and
  observer inspection coverage.
- Representative long runs, performance envelopes, provenance-growth measurements, and evidence
  for nontrivial emergence.

Optional LLM wording is neither implemented nor scheduled. It remains behind a terminal maturity
gate and would be removable, non-authoritative, and downstream of deterministic Explanation.

## Architecture

```text
domain state and physical carriers
    -> deterministic READ / PROPOSE / REDUCE / COMMIT scheduler
    -> authoritative world state plus causal provenance
    -> persistence, replay, experiments, and typed analytics
    -> bounded observer read model and Explanation IR
    -> versioned Protocol Buffer transport
    -> non-authoritative Tauri / React observer
```

The workspace is split into domain crates:

- `causafera-types`, `causafera-core`, and the domain crates define validated primitives and
  operations.
- `causafera-runtime` composes authoritative execution.
- `causafera-persistence`, `causafera-lab`, `causafera-explanation`, and the observer crates provide
  save/resume, experiments, interpretation, and read-only inspection.

For the full design, see the [documentation index](docs/index.md),
[architecture invariants](docs/architecture/invariants.md), and
[Detailed Development rebaseline](docs/architecture/detailed-development-rebaseline.md).

## Quick start

### Prerequisites

| Dependency | Required version |
| --- | --- |
| Git | Current supported release |
| Rust | 1.97.1 with `rustfmt` and Clippy, pinned by `rust-toolchain.toml` |
| Node.js | 20.x or 22.x; Node.js 21.x is outside the locked Vite engine range |
| pnpm | 9.15.9 |

Building the desktop observer on Linux additionally requires GTK 3, WebKitGTK 4.1, Ayatana
AppIndicator 3, and librsvg development packages. Other platforms require the standard
[Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/).

### Verify the workspace

From the repository root:

```bash
cargo metadata --format-version 1 --no-deps
cargo run --bin causafera -- doctor
cargo test --workspace --all-features
pnpm install --frozen-lockfile
pnpm build
```

The `doctor` command verifies core runtime identities and determinism prerequisites. The test suite
is substantial; these commands validate the repository but do not install a playable game.

### Keep a run on disk

```bash
cargo run --release --bin causafera -- save --ticks 100 --path target/example-history
cargo run --release --bin causafera -- open --path target/example-history
```

`save` writes a V10 history: inputs, commits and checkpoints, from which causal records are replayed
when asked for. The legacy V9 runtime and its bundle are still behind `--history-format v9`, to
compare with older runs and to feed `upgrade-to-v10`; they get no new work and are not the place for
a new world.

### Run the desktop observer

After installing the platform prerequisites:

```bash
pnpm --dir apps/observer desktop
```

The process is long-running; stop it with `Ctrl+C`. Browser-only Vite mode intentionally cannot
replace the Tauri transport with demonstration data. See the
[observer application guide](docs/ui/observer-application.md) for data flow and platform details.

## Validation

### Rust

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo run -p xtask -- ci
```

### Frontend

```bash
pnpm install --frozen-lockfile
pnpm lint
pnpm typecheck
pnpm build
```

[CONTRIBUTING.md](CONTRIBUTING.md) contains the complete validation suite, including audit-tool
tests and dependency advisory checks. GitHub Actions runs equivalent Rust and frontend gates.

> [!NOTE]
> The project makes no advisory-free, supported-binary, or production-security claim. Known
> dependency advisories and persistence threat-model limitations are documented in
> [SECURITY.md](SECURITY.md).

## Repository layout

| Path | Purpose |
| --- | --- |
| `crates/` | Authoritative Rust types, domains, runtime, persistence, analytics, CLI, and lab |
| `apps/observer/` | Tauri 2 and React desktop observer |
| `packages/observer-protocol/` | TypeScript Protocol Buffer decoding and observer protocol types |
| `proto/` | Versioned observer Protocol Buffer schemas |
| `tests/` | Cross-crate architecture and determinism tests |
| `tools/xtask/` | Canonical Rust CI orchestration |
| `tools/audit/` | Reproducible maturity-audit schemas, fixtures, and regression tests |
| `docs/` | Vision, invariants, architecture, ontology, subsystems, roadmap, ADRs, and RFCs |
| `docs/media/` | Screenshots of real runtime output, with the seed and tick each was taken at |
| `plans/` | Accepted, active, draft, and completed ExecPlans |

## Roadmap

Causafera is in the open-ended **Detailed Development Program**. Work is sequenced through accepted,
bounded ExecPlans rather than a promised final phase number:

1. Deepen authoritative simulation and real cross-domain coupling.
2. Keep Explanation and analytics causally inspectable as capabilities mature.
3. Add bounded observer read models required for validation.
4. Batch coherent UI milestones after read models stabilize.
5. Consider optional LLM surface wording only after the terminal maturity gate.

The [roadmap](docs/roadmap/roadmap.md) is the authoritative status source. The
[documentation index](docs/index.md) provides the complete documentation tree.

## Governance and contributing

Causafera is an author-led free and open-source project. It is open for inspection, research,
modification, forks, and aligned contributions, while its canonical philosophy, architecture, and
roadmap remain under the sole direction of the maintainer, currently
[`Sir-Starch`](https://github.com/Sir-Starch). Contributing does not automatically create governance
rights, and technically valid work may be declined because it does not fit the project's vision.
Anyone wanting materially different behaviour is free to fork under the public licences.
[GOVERNANCE.md](GOVERNANCE.md) is the authoritative statement of all of this.

The engine is free and open source so that its results can be inspected, reproduced, and verified
independently. Source availability is not itself evidence that those results are correct; that comes
from deterministic replay, tests, recorded provenance, documented assumptions, and reproducible
experiments.

Read [CONTRIBUTING.md](CONTRIBUTING.md) before proposing changes. It defines the contribution flow,
architectural requirements, validation commands, the policy on AI-assisted contributions, and the
Contributor License Agreement requirements.

> [!NOTE]
> External contributions may be merged once the contributor has accepted the
> [CLA](CLA.md), the required checks pass, and the maintainer approves the change. `license/cla` is
> a required status check on `main`; opening a pull request does not by itself accept the CLA. The
> maintainer can explicitly bypass required checks when merging a PR, while the CLA requirement for
> external contributions remains project policy.

| Resource | Purpose |
| --- | --- |
| [Governance](GOVERNANCE.md) | Decision-making authority, forks, and why the engine is FOSS |
| [Contributing guide](CONTRIBUTING.md) | Contribution flow, validation requirements, and AI-agent policy |
| [Contributor License Agreement](CLA.md) | Terms governing accepted contributions |
| [Security policy](SECURITY.md) | Vulnerability reporting and known limitations |
| [Support guidance](SUPPORT.md) | Issue filing, questions, and project scope |

## Licenses

Causafera uses separate licenses for software and explanatory documentation:

- Source code and software components are licensed under [GNU Affero General Public License v3.0 only](LICENSE) (`AGPL-3.0-only`).
- Documentation and non-code assets are licensed under [Creative Commons Attribution-ShareAlike 4.0 International](LICENSE-CC-BY-SA-4.0) (`CC-BY-SA-4.0`), unless explicitly stated otherwise.
- Third-party dependencies retain their own licenses.
- Contributions are governed by the existing [CLA](CLA.md) plus the applicable public outbound
  license. Contributors retain their copyright; the CLA transfers no ownership and does not replace
  the public licenses.
- The CLA preserves the possibility of alternative commercial or proprietary licensing in future.
  That possibility is additional to the public licenses and cannot revoke the license already
  granted to any release in which a contribution has been published.

---

<div align="center">
  <sub>
    <a href="#causafera">Back to top</a>
  </sub>
</div>
