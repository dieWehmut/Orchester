import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setImmediate as tick } from 'node:timers/promises';
import { readDesktop } from '../desktop.mjs';
import { createCatalog } from '../catalog.mjs';
import { createDelegation } from '../delegation.mjs';
import { ProviderError } from '../network.mjs';

const saved = {
  id: 'a'.repeat(64), alias: 'review', role: 'Reviewer', provider: 'Local', model: 'existing',
  protocol: 'responses', destination: 'https://example.org', maxTokens: 256, timeoutMs: 30000,
  keyConfigured: true,
};
const request = { alias: 'review', task: 'check', material: 'selected', inputVersion: 'v1' };
const serviceFor = (manual, invoke) => createDelegation(createCatalog({
  load: () => manual, preferences: { read: () => null },
  desktop: { enabled: () => true, installed: () => true, read: () => readDesktop(invoke) },
}));

test('desktop listing refreshes grants, suppresses demos and pins the approved destination', async () => {
  let entries = [saved];
  const sent = [];
  const service = serviceFor(new Map([['mock', { info: { simulated: true } }]]), async (payload, signal) => {
    if (payload.op === 'list') return { collaborators: entries, unavailable: 1 };
    sent.push(payload);
    assert.ok(signal instanceof AbortSignal);
    if (!entries.length) throw new ProviderError('stale_selection');
    return { output: 'reviewed', ignored: 'redacted' };
  });
  assert.deepEqual(await service.call('delegate', request), { error: 'list_required' });
  const list = await service.call('list_collaborators', {});
  assert.equal(list.unavailable, 1);
  assert.equal(list.collaborators.length, 1);
  assert.equal(list.collaborators[0].source, 'orchester');
  assert.equal(list.collaborators[0].keyConfigured, true);
  assert.ok(!JSON.stringify(list).includes(saved.id));
  const first = await service.call('delegate', request);
  await tick();
  const result = service.call('get_result', { jobId: first.jobId });
  assert.equal(result.output, 'reviewed');
  assert.ok(!JSON.stringify(result).includes('redacted'));
  assert.deepEqual(sent[0], {
    op: 'delegate', alias: 'review', id: saved.id, role: saved.role, maxTokens: 256,
    timeoutMs: 30000, task: 'check', material: 'selected',
  });
  entries = [];
  assert.deepEqual(await service.call('delegate', request), { error: 'stale_selection' });
  assert.deepEqual((await service.call('list_collaborators', {})).collaborators, []);
  assert.deepEqual(await service.call('delegate', request), { error: 'unknown_alias' });
  assert.equal(sent.length, 1);
});

test('an alias collision or invalid worker reply invalidates the last inventory', async () => {
  let entries = [saved];
  const service = serviceFor(new Map(), async () => ({ collaborators: entries }));
  assert.equal((await service.call('list_collaborators', {})).collaborators.length, 1);
  entries = [saved, saved];
  assert.deepEqual(await service.call('list_collaborators', {}), { error: 'duplicate_alias' });
  assert.deepEqual(await service.call('delegate', request), { error: 'duplicate_alias' });
  entries = [{ ...saved, id: 'wrong' }];
  assert.deepEqual(await service.call('list_collaborators', {}), { error: 'invalid_config' });
  const manual = new Map([['review', { info: { simulated: false } }]]);
  const collision = serviceFor(manual, async () => ({ collaborators: [saved] }));
  assert.deepEqual(await collision.call('list_collaborators', {}), { error: 'duplicate_alias' });
});
