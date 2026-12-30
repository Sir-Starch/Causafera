/**
 * Events of the session, named by address.
 *
 * A scoped answer cites events by their position in its own table, which means
 * nothing outside it. The observer compares and highlights events across
 * answers, so each position is replaced by the whole address, packed into one
 * integer without loss. Packed identifiers order as the addresses do.
 */

import {
  mapSummaryEvents,
  mapWorldEvents,
  type EventReference,
  type ExplanationReport,
  type FieldRaster,
  type ScopedExplanation,
  type ScopedFieldRaster,
  type ScopedRuntimeSummary,
  type ScopedWorldSnapshot,
  type WorldChunkSnapshot,
  type RuntimeSummary,
} from "@causafera/observer-protocol";

/** Bit widths of the address fields, most significant first. */
const WIDTHS = [64n, 32n, 32n, 64n, 32n, 16n] as const;

/** Zero stays free: it is how a lattice says that no event changed a cell. */
export function packEvent(event: EventReference): bigint {
  const parts = [
    event.completedTick,
    BigInt(event.stableProducerId),
    BigInt(event.operationSchemaId),
    event.stableSubjectId,
    BigInt(event.operationOrdinal),
    BigInt(event.substage),
  ];
  return parts.reduce((held, part, index) => (held << WIDTHS[index]!) | part, 0n) + 1n;
}

export function unpackEvent(id: bigint): EventReference {
  let rest = id - 1n;
  const parts = [...WIDTHS].reverse().map((width) => {
    const part = rest & ((1n << width) - 1n);
    rest >>= width;
    return part;
  });
  const [substage, ordinal, subject, operation, producer, tick] = parts as [
    bigint,
    bigint,
    bigint,
    bigint,
    bigint,
    bigint,
  ];
  return {
    completedTick: tick,
    stableProducerId: Number(producer),
    operationSchemaId: Number(operation),
    stableSubjectId: subject,
    operationOrdinal: Number(ordinal),
    substage: Number(substage),
  };
}

/** The identifier a one-based position of `events` stands for. */
function at(events: readonly EventReference[], position: bigint): bigint {
  const event = events[Number(position) - 1];
  if (event === undefined) throw new Error(`no event at position ${position}`);
  return packEvent(event);
}

export type ObservedSummary = RuntimeSummary & {
  /** Identifies the state. A session of this kind has no other digest. */
  continuationRoot: Uint8Array;
};

export function observedSummary(scoped: ScopedRuntimeSummary): ObservedSummary {
  return {
    ...mapSummaryEvents(scoped.summary, (position) => at(scoped.events, position)),
    continuationRoot: scoped.continuationRoot,
  };
}

export function observedWorld(scoped: ScopedWorldSnapshot): WorldChunkSnapshot {
  return mapWorldEvents(scoped.world, (position) => at(scoped.events, position));
}

export function observedRaster(scoped: ScopedFieldRaster): FieldRaster {
  return {
    ...scoped.raster,
    cellTraces: scoped.cellEvents.map((event) => (event === null ? 0n : packEvent(event))),
    generationTraceId: scoped.generationEvent === null ? 0n : packEvent(scoped.generationEvent),
  };
}

export function observedExplanation(scoped: ScopedExplanation): ExplanationReport {
  return {
    ...scoped.report,
    frames: scoped.report.frames.map((frame) => ({
      ...frame,
      claims: frame.claims.map((claim) => ({
        ...claim,
        evidenceTraceIds: claim.evidenceTraceIds.map((position) => at(scoped.events, position)),
      })),
    })),
  };
}
