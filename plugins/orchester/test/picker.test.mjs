import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { createCatalog } from '../catalog.mjs';
import { readDesktop } from '../desktop.mjs';
import { ProviderError } from '../network.mjs';
import { callPicker } from '../picker.mjs';
import { preferencesAt } from '../preference.mjs';
import { fakeWorker } from './worker-fixture.mjs';

const grant = {
  id: 'a'.repeat(64), model_id: 'orchester-review-' + 'a'.repeat(16),
  alias: 'review', role: '校对', provider: 'My provider', model: 'my-model',
  protocol: 'responses', destination: 'https://example.org', maxTokens: 256, timeoutMs: 30000,
  keyConfigured: true, extra: 'hidden',
};
const selected = { source: 'desktop', alias: grant.alias, model_id: grant.model_id };
const manual = {
  info: { alias: 'review', provider: 'Other', model: 'manual-model', role: '校对',
    source: 'standalone', simulated: false, destination: 'https://standalone.example' },
  modelId: 'b'.repeat(64), apiKeyEnv: 'ORCHESTER_TEST_MISSING_KEY',
};

function fixture(t) {
  const home = mkdtempSync(join(tmpdir(), 'orchester-picker-'));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const directory = join(home, '.orchester');
  mkdirSync(directory);
  return { home, prefs: preferencesAt(home), file: join(directory, 'collaborator.json') };
}

function provider(t, handler) {
  const local = fixture(t);
  const calls = [];
  const invoke = async payload => {
    calls.push(payload);
    return handler(payload, local.file);
  };
  const desktop = { installed: () => true, enabled: () => true, invoke, read: () => readDesktop(invoke) };
  const entries = new Map();
  const catalog = createCatalog({ load: () => entries, desktop, preferences: local.prefs });
  const call = (name, args = {}) => callPicker(name, args, catalog);
  return { ...local, call, calls, desktop, entries, catalog };
}

test('current-chat picker selects and clears only validated full desktop slugs, with no prompt', async t => {
  const { call, calls, catalog, file } = provider(t, (payload, path) => {
    if (payload.op === 'list') return { collaborators: [grant], token: 'hidden' };
    if (payload.op === 'set_collaborator') {
      writeFileSync(path, JSON.stringify({ ...selected, version: 1 }));
      return { ...selected, selected: true, token: 'hidden' };
    }
    assert.equal(payload.op, 'clear_collaborator');
    rmSync(path);
    return { cleared: true, token: 'hidden' };
  });
  assert.equal((await call('model_picker')).selected, null);
  const choice = await call('set_collaborator', { model: grant.model_id });
  assert.deepEqual(choice, { ...selected, selected: true });
  assert.deepEqual(JSON.parse(readFileSync(file)), { ...selected, version: 1 });
  const refresh = await call('refresh_model_picker');
  assert.deepEqual(refresh.selected, selected);
  assert.equal(refresh.models[0].model, grant.model_id);
  assert.equal(refresh.models[0].source, 'desktop');
  assert.doesNotMatch(JSON.stringify(refresh), /hidden|a{64}/);
  assert.equal((await catalog.resolve()).info.alias, grant.alias);
  assert.deepEqual(await call('clear_collaborator'), { cleared: true });
  assert.equal((await call('model_picker')).selected, null);
  assert.deepEqual(calls.filter(c => c.op !== 'list'), [
    { op: 'set_collaborator', model: grant.model_id }, { op: 'clear_collaborator' },
  ]);
});

test('stale grants from an uninstalled desktop allow explicit standalone use, never implicit redirection', async t => {
  const { call, calls, entries, file, catalog, desktop } = provider(t, () => ({ collaborators: [grant] }));
  writeFileSync(file, JSON.stringify({ ...selected, version: 1 }));
  await catalog.list();
  desktop.installed = () => false;
  entries.set('review', manual);
  const picker = await call('refresh_model_picker');
  assert.equal(picker.desktopUnavailable, true);
  assert.equal(picker.staleSelection, true);
  assert.equal(picker.selected, null);
  assert.equal(picker.models[0].source, 'standalone');
  assert.equal(picker.models[0].available, false);
  await assert.rejects(catalog.resolve(), /stale_selection/);
  await assert.rejects(catalog.resolve('review'), /stale_selection/);
  await catalog.list();
  assert.equal(await catalog.resolve('review'), manual);
  assert.deepEqual(await call('clear_collaborator'), { cleared: true });
  assert.deepEqual(calls, [{ op: 'list' }]);
});

test('authorization failures, broken workers and crafted receipts cannot fall back to standalone', async t => {
  for (const error of ['access_denied', 'desktop_unavailable', 'missing_or_invalid_key', 'invalid_config']) {
    const { call, entries, catalog } = provider(t, () => { throw new ProviderError(error); });
    entries.set('review', manual);
    assert.deepEqual(await call('model_picker'), { error });
    assert.deepEqual(await call('set_collaborator', { model: manual.modelId }), { error });
    await assert.rejects(catalog.resolve('review'), new RegExp(error));
  }
  const { call } = provider(t, payload => payload.op === 'list' ? { collaborators: [grant] } :
    { ...selected, selected: true, source: 'standalone', secret: 'hidden' });
  assert.deepEqual(await call('set_collaborator', { model: grant.model_id }), { error: 'stale_selection' });
  const wrong = provider(t, () => ({ collaborators: [{ ...grant, model_id: 'orchester-review-0000000000000000' }] }));
  assert.deepEqual(await wrong.call('model_picker'), { error: 'invalid_config' });
});

test('malformed or extra arguments never reach a desktop worker', async t => {
  const { call, calls } = provider(t, () => assert.fail('worker was invoked'));
  for (const args of [[], null, 0, '', { command: 'run' }, { path: 'file' }]) {
    for (const name of ['model_picker', 'refresh_model_picker', 'clear_collaborator']) {
      assert.deepEqual(await call(name, args), { error: 'invalid_arguments' });
    }
  }
  for (const args of [null, [], {}, { model: grant.model_id, prompt: 'hello' },
    ...['../bin', 'C:\\file', '--flag', 'a;cmd', 'a\n', 'a'.repeat(129), '', 1, [grant.model_id]]
      .map(model => ({ model }))]) {
    assert.deepEqual(await call('set_collaborator', args), { error: 'invalid_arguments' });
  }
  assert.deepEqual(await call('open_model_chat', {}), { error: 'invalid_arguments' });
  assert.deepEqual(calls, []);
});

test('worker pipe forwards only fixed operation fields and no standalone credentials',
  { skip: process.platform === 'win32' && 'POSIX stand-in for the Windows executable' }, t => {
    const { home } = fixture(t);
    const worker = fakeWorker(home);
    worker.respond({ collaborators: [grant] });
    const bridge = new URL('../desktop.mjs', import.meta.url).href;
    const code = "import {readDesktop} from " + JSON.stringify(bridge) +
      "; const listing = await readDesktop(); console.log(JSON.stringify(listing.entries[0].info))";
    const result = execFileSync(process.execPath, ['--input-type=module', '-e', code], {
      cwd: home, env: { HOME: home, LOCALAPPDATA: home, ORCHESTER_SLOT1_KEY: 'hidden' }, encoding: 'utf8',
    });
    assert.doesNotMatch(result, /hidden/);
    assert.equal(JSON.parse(result).alias, 'review');
    assert.deepEqual(worker.calls(), [{ op: 'list' }]);
  });
