#!/usr/bin/env node
// The live TypeScript decoder against V10 ("scoped") payloads, which name events
// by address: a table of event references and one-based positions into it.
//
// Every payload is built from bytes, not from an encoder, so a mistake shared
// with the Rust encoder cannot make the decoder look correct. The Rust side is
// tested in `crates/causafera-observer-wire/tests/protocol.rs`.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import test from 'node:test';

const PACKAGE_ROOT = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  '..',
  '..',
  'packages',
  'observer-protocol',
);

const outDir = mkdtempSync(path.join(tmpdir(), 'causafera-observer-protocol-scoped-'));
process.on('exit', () => rmSync(outDir, { recursive: true, force: true }));
const compiled = spawnSync(
  path.join(PACKAGE_ROOT, 'node_modules', '.bin', 'tsc'),
  [
    'src/index.ts',
    '--outDir',
    outDir,
    '--target',
    'ES2020',
    '--module',
    'ESNext',
    '--moduleResolution',
    'bundler',
  ],
  { cwd: PACKAGE_ROOT, encoding: 'utf8' },
);
assert.equal(compiled.status, 0, `${compiled.stdout}${compiled.stderr}`);
const live = await import(pathToFileURL(path.join(outDir, 'index.js')).href);

function varint(value) {
  const out = [];
  let remaining = BigInt(value);
  while (remaining >= 0x80n) {
    out.push(Number((remaining & 0x7fn) | 0x80n));
    remaining >>= 7n;
  }
  out.push(Number(remaining));
  return out;
}

const scalar = (field, value) => [...varint(field << 3), ...varint(value)];
const bytes = (field, value) => [...varint((field << 3) | 2), ...varint(value.length), ...value];
const double = (field, value) => {
  const held = new Uint8Array(8);
  new DataView(held.buffer).setFloat64(0, value, true);
  return [...varint((field << 3) | 1), ...held];
};
const payload = (...parts) => Uint8Array.from(parts.flat());

/** An event of tick `tick`; every other part is told apart by its value. */
const event = (tick) => [
  ...scalar(1, tick),
  ...scalar(2, 2),
  ...scalar(3, 3),
  ...scalar(4, 4),
  ...scalar(5, 5),
  ...scalar(6, 6),
];
const reference = (tick) => ({
  completedTick: BigInt(tick),
  stableProducerId: 2,
  operationSchemaId: 3,
  stableSubjectId: 4n,
  operationOrdinal: 5,
  substage: 6,
});

const report = (...cited) =>
  [
    scalar(1, 9),
    bytes(2, [
      ...scalar(1, 4),
      ...bytes(2, [
        ...scalar(1, 26),
        ...bytes(2, scalar(1, 14)),
        ...double(3, 1),
        ...cited.flatMap((position) => scalar(4, position)),
        ...bytes(5, scalar(1, 0)),
        ...scalar(6, 1),
      ]),
      ...scalar(3, 1),
    ]),
    scalar(3, 1),
  ].flat();

const explanation = (ticks, ...cited) =>
  payload(bytes(1, report(...cited)), ...ticks.map((tick) => bytes(2, event(tick))));

test('the query kinds of a V10 session are the ones Rust numbers', () => {
  assert.equal(live.QueryKind.ScopedFieldRaster, 5);
  assert.equal(live.QueryKind.ScopedWorldChunks, 6);
  assert.equal(live.QueryKind.ScopedRuntimeSummary, 7);
  assert.equal(live.QueryKind.ScopedExplanation, 8);
});

test('a scoped explanation cites listed events by position', () => {
  const decoded = live.decodeScopedExplanation(explanation([3, 4], 1, 2));
  assert.deepEqual(decoded.events, [reference(3), reference(4)]);
  assert.deepEqual(decoded.report.frames[0].claims[0].evidenceTraceIds, [1n, 2n]);
  for (const bad of [explanation([3, 4], 0), explanation([3, 4], 3)]) {
    assert.throws(() => live.decodeScopedExplanation(bad), /event position/);
  }
  for (const bad of [explanation([4, 3], 1), explanation([3, 3], 1)]) {
    assert.throws(() => live.decodeScopedExplanation(bad), /ascending/);
  }
  assert.throws(() => live.decodeScopedExplanation(payload(bytes(2, event(3)))), /report/);
});

const lattice = (...extra) => [
  ...scalar(1, 1),
  ...scalar(5, 1),
  ...scalar(7, 1),
  ...scalar(8, 1),
  ...bytes(9, [0]),
  ...extra,
];

test('a scoped field raster names each cell by position, zero being no event', () => {
  const raster = (cells, generation, ...extra) =>
    payload(
      bytes(1, lattice(...extra)),
      bytes(2, event(3)),
      bytes(3, cells.flatMap((position) => varint(position))),
      scalar(4, generation),
    );
  const decoded = live.decodeScopedFieldRaster(raster([1], 0));
  assert.deepEqual(decoded.cellEvents, [reference(3)]);
  assert.equal(decoded.generationEvent, null);
  assert.deepEqual(live.decodeScopedFieldRaster(raster([0], 1)).cellEvents, [null]);
  assert.throws(() => live.decodeScopedFieldRaster(raster([2], 0)), /event position/);
  assert.throws(() => live.decodeScopedFieldRaster(raster([1, 1], 0)), /cells/);
  // A trace number has no meaning here.
  assert.throws(() => live.decodeScopedFieldRaster(raster([1], 0, ...scalar(12, 7))), /trace/);
});

const chunk = (latest) =>
  [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
    .flatMap((field) => scalar(field, field === 1 ? 1 : 0))
    .concat(scalar(13, latest));

const world = (latest, audited) =>
  payload(
    bytes(1, [...scalar(1, 4), ...bytes(2, chunk(latest))]),
    bytes(2, event(3)),
    scalar(3, audited),
  );

test('a scoped world names its events by position', () => {
  const decoded = live.decodeScopedWorldSnapshot(world(1, 1));
  assert.equal(decoded.world.chunks[0].latestTraceId, 1n);
  assert.deepEqual(decoded.events, [reference(3)]);
  assert.equal(decoded.audited, true);
  assert.equal(live.decodeScopedWorldSnapshot(world(1, 0)).audited, false);
  assert.throws(() => live.decodeScopedWorldSnapshot(world(2, 1)), /event position/);
  assert.throws(() => live.decodeScopedWorldSnapshot(world(0, 1)), /event position/);
});

const summaryFields = (latestTrace) =>
  [
    ...[1, 2, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22].flatMap(
      (field) => scalar(field, 0),
    ),
    ...scalar(23, latestTrace),
    ...bytes(3, new Array(32).fill(0)),
    ...bytes(4, new Array(32).fill(0)),
  ];

const summary = (latestTrace, root) =>
  payload(bytes(1, summaryFields(latestTrace)), bytes(3, root), scalar(4, 6));

test('a scoped summary carries the continuation root and no trace head', () => {
  const root = new Array(32).fill(7);
  const decoded = live.decodeScopedRuntimeSummary(summary(0, root));
  assert.deepEqual(decoded.continuationRoot, Uint8Array.from(root));
  assert.equal(decoded.countedFromTick, 6n);
  assert.deepEqual(decoded.events, []);
  assert.throws(() => live.decodeScopedRuntimeSummary(summary(1, root)), /trace/);
  assert.throws(() => live.decodeScopedRuntimeSummary(summary(0, [7])), /32 bytes/);
});
