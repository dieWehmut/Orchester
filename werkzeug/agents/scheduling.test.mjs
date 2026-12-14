import assert from 'node:assert/strict';
import test from 'node:test';

import { capacity, conflicts, pending } from './runner.mjs';

const MiB = 1024 * 1024;
const GiB = 1024 * MiB;

const writer = (files, cwd = '/repo') => ({ cwd, write: true, files });

test('capacity has no fixed concurrency ceiling and can exceed 20 launches', () => {
  assert.equal(capacity(0, null, 32 * GiB, 32 * GiB, 0), 160);
  assert.equal(capacity(0, 0, 64 * GiB, 64 * GiB, 0), 323);
  assert.equal(capacity(0, undefined, 64 * GiB, 64 * GiB, 0), 323);
});

test('capacity honors explicit ceilings above 20 and subtracts active agents', () => {
  assert.equal(capacity(0, 25, 48 * GiB, 64 * GiB, 0), 25);
  assert.equal(capacity(4, 30, 48 * GiB, 64 * GiB, 0), 26);
  assert.equal(capacity(30, 30, 48 * GiB, 64 * GiB, 0), 0);
  assert.equal(capacity(31, 30, 48 * GiB, 64 * GiB, 0), 0);
});

test('capacity reserves memory for the host before computing a launch wave', () => {
  assert.equal(capacity(0, null, 8 * GiB, 8 * GiB, 0), 37);
  assert.equal(capacity(0, null, 2 * GiB, 2 * GiB, 0), 8);
  assert.equal(capacity(1, null, 968 * MiB, 8 * GiB, 0), 1);
  assert.equal(capacity(1, null, 967 * MiB, 8 * GiB, 0), 0);
});

test('capacity allows one initial launch under memory pressure and stops additional ones', () => {
  assert.equal(capacity(0, 0, 0, 8 * GiB, 0), 1);
  assert.equal(capacity(1, 0, 0, 8 * GiB, 0), 0);
  assert.equal(capacity(0, 25, 100 * MiB, 8 * GiB, 0), 1);
  assert.equal(capacity(1, 25, 100 * MiB, 8 * GiB, 0), 0);
});

test('capacity accounts for peak RSS and the minimum per-launch memory estimate', () => {
  assert.equal(capacity(1, 0, 8 * GiB, 8 * GiB, 64 * MiB), 37);
  assert.equal(capacity(1, 0, 8 * GiB, 8 * GiB, 512 * MiB), 10);
  assert.equal(capacity(1, 0, 8 * GiB, 8 * GiB, 8 * GiB), 0);
});

test('conflicts detects identical paths and nested file scopes in one working directory', () => {
  assert.equal(conflicts(writer(['src/app.js']), writer(['src/app.js'])), true);
  assert.equal(conflicts(writer(['src/app']), writer(['src/app/main.js'])), true);
  assert.equal(conflicts(writer(['src/app/main.js']), writer(['src/app'])), true);
  assert.equal(
    conflicts(
      writer(['README.md', 'src/app']),
      writer(['docs/guide.md', 'src/app/main.js']),
    ),
    true,
  );
});

test('conflicts allows disjoint files and path-prefix lookalikes', () => {
  assert.equal(conflicts(writer(['src/app/main.js']), writer(['src/lib/main.js'])), false);
  assert.equal(conflicts(writer(['src/app']), writer(['src/application'])), false);
  assert.equal(conflicts(writer(['src/app']), writer(['src/app.js'])), false);
  assert.equal(conflicts(writer(['src/app/v1/a.js']), writer(['src/app/v2/a.js'])), false);
});

test('conflicts requires write access and a shared working directory', () => {
  const target = writer(['src/app.js']);
  assert.equal(conflicts(target, { ...target, write: false }), false);
  assert.equal(conflicts({ ...target, write: false }, target), false);
  assert.equal(conflicts({ ...target, write: false }, { ...target, write: false }), false);
  assert.equal(conflicts({ cwd: '/repo', files: ['src/app.js'] }, target), false);
  assert.equal(conflicts(target, writer(['src/app.js'], '/other')), false);
});

test('conflicts treats an empty writer scope as overlapping other writers in the same directory', () => {
  const all = writer([]);
  const scoped = writer(['src/app.js']);
  assert.equal(conflicts(all, scoped), true);
  assert.equal(conflicts(scoped, all), true);
  assert.equal(conflicts(all, writer([])), true);
  assert.equal(conflicts(all, { ...scoped, write: false }), false);
  assert.equal(conflicts(all, writer([], '/other')), false);
});

test('pending includes running, stopping, and queued agents', () => {
  for (const status of ['running', 'stopping', 'queued']) {
    assert.equal(pending({ status, queue: [] }), true);
    assert.equal(pending({ status }), true);
  }
});

test('pending includes queued follow-ups and excludes finished agents with empty queues', () => {
  for (const status of ['completed', 'failed', 'cancelled']) {
    assert.equal(pending({ status, queue: [] }), false);
    assert.equal(pending({ status }), false);
    assert.equal(pending({ status, queue: ['continue'] }), true);
  }
  assert.equal(pending({ queue: ['continue'] }), true);
});

test('nested working directories share a write scope', () => {
  assert.equal(conflicts(writer(['src/app.js'], '/root'), writer(['app.js'], '/root/src')), true);
  assert.equal(conflicts(writer(['src/app.js'], '/root'), writer(['app.js'], '/root/tools')), false);
});
