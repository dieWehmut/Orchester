import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ProviderError } from '../network.mjs';
import { callPicker } from '../picker.mjs';

const custom = { provider: 'orchester', model: 'orchester-review-0123456789abcdef',
  label: '审阅', detail: '示例服务', available: true };
const official = { provider: 'openai', model: 'gpt-test', label: 'GPT Test', detail: 'OpenAI', available: false };
const selected = { provider: custom.provider, model: custom.model };
const opened = { threadId: '00ca1329-b081-4cc2-be65-f6329b914d40', opened: true };

test('picker and refresh re-read the worker, expose only menu fields and put custom models first', async () => {
  const calls = [];
  const invoke = payload => {
    calls.push(payload);
    return { token: 'private', models: calls.length === 1 ? [official, { ...custom, path: 'private' }] : [official] };
  };
  assert.deepEqual(await callPicker('model_picker', {}, invoke), { models: [custom, official] });
  assert.deepEqual(await callPicker('refresh_model_picker', {}, invoke), { models: [official] });
  assert.deepEqual(calls, [{ op: 'picker' }, { op: 'picker' }]);
});

test('opening sends only the exact provider and slug once and filters the receipt', async () => {
  const calls = [];
  for (const args of [selected, { provider: 'openai', model: official.model }]) {
    const result = await callPicker('open_model_chat', args, payload => {
      calls.push(payload);
      return { ...opened, token: 'private', path: 'private' };
    });
    assert.deepEqual(result, opened);
  }
  assert.deepEqual(calls, [
    { op: 'open_chat', ...selected }, { op: 'open_chat', provider: 'openai', model: official.model },
  ]);
});

test('no user-supplied paths, commands, prompts, extra fields or unknown tools reach the worker', async () => {
  const calls = [];
  const invoke = payload => calls.push(payload);
  for (const args of [[], null, 0, '', { command: 'run' }, { path: 'file' }]) {
    for (const name of ['model_picker', 'refresh_model_picker']) {
      assert.deepEqual(await callPicker(name, args, invoke), { error: 'invalid_arguments' });
    }
  }
  for (const args of [null, [], {}, { ...selected, prompt: 'hello' }, { ...selected, timeoutMs: 1 },
    { ...selected, provider: 'other' }, { ...selected, op: 'delegate' },
    ...['../bin', 'C:\\file', '--flag', 'a;cmd', 'a\n', 'a'.repeat(129), '', 1, [custom.model]]
      .map(model => ({ ...selected, model }))]) {
    assert.deepEqual(await callPicker('open_model_chat', args, invoke), { error: 'invalid_arguments' });
  }
  assert.deepEqual(await callPicker('unknown', selected, invoke), { error: 'invalid_arguments' });
  assert.deepEqual(calls, []);
});

test('only documented errors cross the bridge and malformed worker replies fail closed', async () => {
  const failure = { error: 'desktop_unavailable' };
  for (const error of ['stale_selection', 'codex_unavailable', 'desktop_unavailable', 'invalid_arguments']) {
    const invoke = () => { throw new ProviderError(error); };
    assert.deepEqual(await callPicker('open_model_chat', selected, invoke), { error });
  }
  for (const error of [new Error('private'), new ProviderError('secret'), new ProviderError('invalid_config')]) {
    assert.deepEqual(await callPicker('model_picker', {}, () => { throw error; }), failure);
  }
  for (const reply of [null, {}, { models: [null] }, ...[
    { provider: 'other' }, { model: '../file' }, { label: {} }, { detail: 'a\nb' }, { available: 'yes' },
  ].map(item => ({ models: [{ ...custom, ...item }] }))]) {
    assert.deepEqual(await callPicker('model_picker', {}, () => reply), failure);
  }
  for (const reply of [null, {}, { ...opened, opened: false }, { ...opened, threadId: 'secret' }]) {
    assert.deepEqual(await callPicker('open_model_chat', selected, () => reply), failure);
  }
});
