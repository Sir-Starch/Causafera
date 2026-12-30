# Observer Application

The desktop observer is a Tauri 2 + React application in `apps/observer`. It is a read-only client
of observer protocol v1, with a narrow exception for session execution controls that select the
seed, reset the session, or request a bounded number of scheduler ticks.

## Data Path

```text
Runtime / ExperimentRunner
    → ObserverSnapshot / ObserverWorldSnapshot / ExplanationReport
    → ProtocolHandler / ObserverStreamHub
    → protobuf v1 bytes through Tauri commands
    → TypeScript decoder (@causafera/observer-protocol)
    → presentation models (src/observer/models.ts)
    → React areas
```

React never receives `Runtime`, `RuntimeState`, terrain storage, mana fields, actor state, or
provenance stores. It receives decoded protobuf values only. The disconnected browser build shows
an explicit unavailable state and never substitutes demonstration data.

## Frontend Architecture

| Layer | Location | Responsibility |
|-------|----------|----------------|
| Transport | `src/observer/transport.ts` | Byte channel, digest verification, exchange log |
| Session | `src/observer/session.ts` | Connection lifecycle, run loop, bounded buffers |
| Store | `src/observer/store.ts` | `useSyncExternalStore` container, feed demand registry |
| Presentation models | `src/observer/models.ts` | Typed reductions of protocol payloads |
| Capability register | `src/observer/capability.ts` | What the instrument can and cannot observe |
| Claim descriptors | `src/observer/claims.ts` | How to read each Explanation claim schema |
| Design system | `src/design/*.css` | Tokens, chrome, surfaces, controls, data, charts |
| Visualisation | `src/viz/*` | Canvas chart recorder, chart profile, condition ladder |
| Map | `src/map/*` | Chart projection, lens catalogue, renderer, lens dock, legend |
| Areas | `src/areas/*` | Observatory, Survey, Flux, Assay, Instrument |

There is no state-management dependency. The store is about a hundred lines and is driven from
outside React by the session controller, so the connection is not tied to component mounting.

### Scoped feeds

An area declares the feeds it needs with `useFeed`. The session polls the world query only while at
least one mounted consumer demands it, which is the frontend half of the scoped-subscription rule
in `docs/observer/backpressure.md`: a closed panel produces no traffic.

### Bounded buffers

| Buffer | Bound | Location |
|--------|-------|----------|
| Ticks per advance | 64 | `src-tauri/src/session.rs` |
| Material surface transition window | 64 | `causafera-observer-api` |
| Observer-side summary series | 256 frames | `HISTORY_CAPACITY` |
| Exchange log | 120 entries | `EXCHANGE_CAPACITY` |
| Runtime stream | capacity 1, latest-state-wins | `src-tauri/src/session.rs` |

The summary series is presentation state assembled from received frames. It is not authoritative
history, and every surface that plots it says so.

## Areas

| Area | Reads | Purpose |
|------|-------|---------|
| Observatory | Runtime summary, world chunks, transition window | Run identity, instrument cluster, mana field, causal accretion, action admission |
| Chart | World chunks, transition window | Interactive map of the chunk lattice under analytical lenses, plus the chart profile, chunk register and inspector |
| Flux | Runtime summary series, transition window, gate window | Rate recorders, surface condition ladder, transition ledger, gate transitions |
| Assay | Explanation IR | Typed claims with evidence state, confidence, comparison, trace anchors |
| Instrument | Negotiation, exchange log, capability register | Protocol state, real transport measurements, coverage register |

Areas are independent. Switching areas changes no simulation state and no other area.

## Session Envelope

The default interactive session uses a real deterministic runtime with eight promoted actors, two
sensors per actor, a nine-chunk square block of active chunks in the demonstrated configuration, and
a causal bootstrap population of 512. The comparative Explanation query runs the existing replay-verified
control/intervention experiment within its in-memory experiment envelope.

Pause is local: the UI stops requesting tick batches.

### Water

The session configures hydrology on, because an instrument pointed at a world with no water can only
demonstrate its own empty states. What it declares is configuration rather than a fixture: a grid
metric, substrate parameters the bootstrap derives its coefficients from, and a recurring rainfall as
explicit forcing records. Where the water ends up is the solver's answer against the generated
terrain — there is no authored landscape and no placed body of water.

The parameters are chosen for the reading. A thin sheet everywhere at bootstrap drains into the low
ground of the measured relief over the first few ticks, so the chart opens on water finding its
basins; surface head is ground elevation plus ponding depth, which makes that descent the solver
reading the terrain rather than an animation. The subsurface starts above its baseflow threshold so
the slow store participates from the beginning, and rain falls on the origin chunk often enough to
watch and far enough apart that each runoff is its own event.

The parameters are not shaped around any session limit. The desktop session runs the continuation
runtime with its journal in a temporary directory that is removed with the session, so the V9 export
cap that refused a wet nine-chunk session after some fourteen ticks does not apply: 512 wet ticks
ran without a refusal (seed 7, one release run, about 1.8 s per 64 ticks).

### What a session shows

An unaudited session records nothing about a tick that nobody looks at. The last tick of each
advance is therefore run with its evidence, which costs about what replaying it would, and the views
show what that tick moved. Events are named by address: the chip `t6·11.4.0.0.3` is the tick
followed by the producer, operation, subject, ordinal and substage. The session has no event count
and no V9 digests; the header shows the continuation root.

The surface-loop explanation answers from the windows the live state holds. Naming the mana change
behind an effect still replays a tick from the last checkpoint, which took up to about two seconds in
the same measurement.

## Presentation

The visual system is a black outline atlas: white ink on black chart paper, hairline rules, square
corners, and hatching for unsurveyed ground. Nothing glows, nothing is glass, nothing carries a
gradient except the paper itself.

Beneath the whole application lies the chart sheet (`src/components/TerraIncognita.tsx`): an SVG
outline map with coastlines, engraved water lining, interior contour rings, a graticule, portolan
rhumb lines from two compass nodes, depth soundings, a compass rose, and coastlines that break into
survey dashes where the survey was never closed. It is generated from fixed sums of sinusoids, so it
is identical in every session and cannot be mistaken for data (INV-022). Plates sit on it with a
flat, partly transparent fill, so the sheet reads through without harming text.

Colour is disciplined: **the interface chrome is monochrome ink, and hue is reserved entirely for
measured quantities**. A coloured mark on screen therefore always means a simulation quantity and
never decoration. Seven signal hues carry mana, causal traces, resolution, population, physical
events, refusals and water. Evidence states use a separate reserved status palette and always pair a
hue with a word; `Unknown` is drawn as hatched unsurveyed ground rather than as an error.

Selection and activity are drawn, not lit: the run control inverts to paper-on-ink while advancing,
a followed trace anchor is inked solid, a selected register row is ruled, and focus is a hairline.

The signal palette was generated in OKLCH and validated as a categorical palette against the chart
surface for lightness band, chroma floor, protanopia and deuteranopia separation, normal-vision
separation, and contrast. Do not hand-edit the hues in `src/design/tokens.css`; regenerate and
revalidate them.

The water hue was added to an already-generated set rather than regenerated with it, so it was placed
by searching the sRGB cube under those same criteria for the colour whose worst separation from the
existing six is greatest. What it landed on sits on the palette's own floors — L 0.600 like
`refused`, C 0.101 like `trace`, contrast 5.28 inside the 4.70–6.65 range — with its hue centred in
the one gap on the wheel, between the trace teal at −170° and the physical blue at −114°.

Its worst separation from any existing hue is 0.064 OKLab in normal vision, 0.067 under protanopia
and 0.064 under deuteranopia. That is not as wide as the generated six manage among themselves in
normal vision (0.092), and it is deliberately reported rather than rounded up: with six hues already
placed there is no room at this lightness for a seventh that beats them all. It is still wider than
two separations the palette already ships — `mana`/`life` under protanopia at 0.065 and
`resolution`/`physical` under deuteranopia at 0.021 — so adding it does not move the palette's
worst case. An eighth hue should be regenerated with the whole set rather than fitted into what is
left.

Human labels, locale, colour, selected area, selected chunk, plots, and animations are
non-authoritative. Metadata in five locales (`en-US`, `ru-RU`, `zh-Hans`, `de-DE`, `es-ES`) maps
opaque Explanation schema IDs to presentation labels after IR decoding. The language cell in the
meridian switches between them, the choice persists in `localStorage`, and a first run follows the
browser's language preferences before falling back to English. See
`docs/explanation/localization.md`.

### Charts

### Paint cost

Three rules keep the interface responsive under a compositor and survivable without one. The chart
sheet behind the application is painted once into a bitmap rather than kept as live vector art —
about a hundred masked paths under a translucent scrolling workspace would otherwise be
re-rasterised on every frame. The scrolling regions carry `contain: paint`, which bounds repaint to
their own boxes. And interaction state is published only when it changes: pointer movement over the
map repaints the canvas when the reading under the cursor differs, not on every event.

Charts are drawn on a 2D canvas with device-pixel scaling. WebGPU is not used: the current data
scale does not warrant it, and the documented visualisation direction favours 2D and restrained
2.5D. Every recorder carries a single value axis; two magnitudes get two recorders rather than two
scales.

Chart surfaces follow the same line-work discipline: dotted grids, hairline strokes, and **engraved
hatching** instead of gradient washes beneath a curve or across a relief band. Hatching keeps the
plate reading as drawn line-work and survives printing and forced colours, which a translucent fill
does not.

The chart profile draws active chunks as a stacked register — relief, mana, population, causal
activity — in chart coordinate order. It is a profile, not a map: adjacency is ordering, not
measured distance.

### The chart instrument

### The workspace holds instruments and nothing else

No area reserves a row above its instruments. Each used to open with an eyebrow, a display title and
a paragraph of prose, restating what the rail already names in the most expensive vertical space the
sheet has; cutting the prose left a row reserved for one chip, which was the same waste with less in
it. The rule that replaced both is that an area begins with an instrument, and anything it wants to
say about itself goes into an instrument's own chrome:

| Area | What it had above the instruments | Where it lives now |
|------|-----------------------------------|--------------------|
| Observatory | A hero readout of causal traces | First cell of the readout cluster it sat above |
| Chart | Chart and chunk counts | The chart's own caption line, opposite the usage hint |
| Flux | A hero trace rate | Nowhere: the dock's rate register already carries it |
| Explanation | A run control | The report panel's tools slot; the empty state keeps its own |
| Instrument | Nothing | — |

The longer description each area used to print reaches the reader through the rail entry's tooltip,
where it costs no layout. A fuller home for it is an open question rather than a settled one.

The Chart area is built around a pannable, zoomable plan view of one chart's chunk lattice, drawn
on canvas with viewport culling and three levels of detail. Analytical lenses supply what it draws:
a continuous surface, a field of chunk aggregates, proportional symbols, cell marks at real lattice
positions, vectors and isolines. Lens controls float on the chart as a dock of glyphs whose names and
availability arrive on hover, and the legend sits on the chart as a cartouche carrying the ramp the
surface is actually painted in.

Where the observer has sent per-cell lattices, every received chunk is assembled into one field over
the whole surveyed extent and painted as a single image, so the chart reads as a map rather than as a
grid of squares and the graticule steps back to ticks at the intersections. Where only chunk
aggregates exist, one value over one area is drawn as one tint, which is the honest drawing of what
arrived.

Every lens declares whether it is observed, partial, a preview construction, or awaiting a read
model, and the interface draws that difference rather than footnoting it. Ground beyond the received
extent is hatched as unsurveyed. See `docs/ui/map-lenses.md` for the contract and for how to connect
a new domain.

## Keyboard

| Key | Action |
|-----|--------|
| `1`–`5` | Go to area |
| Drag / wheel / click | Pan, zoom and select on the chart |
| Arrows, `+`, `−`, `0` | Pan, zoom and reframe the chart while it has focus |
| `Space` | Run / hold |
| `→` | Advance one batch |
| `I` | Collapse or expand the inspector |
| `Ctrl`/`Cmd` + `K` | Command palette |

## Side panels

The navigation rail and the inspector behave identically: a header carrying one standard collapse
control, a drag handle on the inner edge for width, and a collapsed state that keeps its own expand
control visible. Widths live in workspace state; the shell applies them as custom properties, so a
panel never has a second source of truth for its size.

## Responsive Behaviour

The shell reorganises rather than shrinking. Below 86rem the wordmark yields, below 76rem the
digest run yields, below 68rem the rail collapses to marks and the inspector becomes an overlay,
and below 60rem the brand yields. The transport is the last control to lose space. Beyond 132rem
the workspace stops widening, because past that point the grids stretch panels rather than adding
density.

The meridian is one strip of equal-height cells divided by hairlines, and every control in the
chrome is the same height with the same frame. The link state announces itself only when it is not
simply working: an attached session shows the clock, not a status word.

## Development

```text
pnpm install
pnpm --dir apps/observer desktop
```

Linux uses the installed WebKitGTK 4.1 stack through Tauri 2. When both Wayland and X11 are
available, the `desktop` launcher selects XWayland and disables the DMABUF renderer. That is the
narrow fix for the WebKitGTK protocol failures seen on some NVIDIA and remote-desktop
configurations, and it costs nothing at run time.

Compositing and GPU rendering stay on. Turning them off — which the launcher used to do by
default — disables layer compositing, so every scroll repaints the whole window on the CPU and the
desktop shell becomes markedly slower than the same build in a browser. If a machine still fails
with them on:

```text
CAUSAFERA_SOFTWARE_RENDER=1 pnpm --dir apps/observer desktop
```

Neither switch changes presentation semantics and neither can affect simulation state.

Native Wayland remains available for platform testing:

```text
pnpm --dir apps/observer desktop:raw
# or
CAUSAFERA_NATIVE_WAYLAND=1 pnpm --dir apps/observer desktop
```

### Capture and replay

Frontend work often happens without a graphical session. The capture example drives the same
`ObserverSession` the desktop shell uses and writes the protocol frames it produced:

```text
pnpm --dir apps/observer capture     # writes apps/observer/dev/replay/capture.json
pnpm --dir apps/observer smoke       # renders every area against the capture
pnpm --dir apps/observer dev         # browser session replaying the capture
```

The capture holds authentic deterministic runtime output, not fixture data, and it is decoded by
the production codec. It is available in development builds only, the branch that loads it is
compiled out of production bundles, and the interface marks a replaying session in the meridian
bar, the marginalia strip, and the instrument area. When the capture is absent the observer
reports itself unattached, as it must (INV-039).

`pnpm --dir apps/observer smoke` server-renders every area and inspector dock, in both locales,
with and without a selection, against real captured payloads. It exits successfully when no
capture is present.

The capture defaults to eight single-tick frames, which span the opening drainage and two rainfalls,
so the water lenses are exercised against real lattices rather than only in the state before one has
arrived. Each frame carries whole lattices, so the file grows quickly with more.

## Related Documents

- `docs/ui/views.md` — delivered and planned views
- `docs/ui/map-lenses.md` — the map's lens contract and how to extend it
- `docs/ui/observer-projection-gaps.md` — projections the frontend is waiting on
- `docs/observer/architecture.md` — observer layer providing view data
- `docs/observer/backpressure.md` — delivery policies and scoped subscriptions
