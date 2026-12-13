import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

async function client(t, collaborators, keys = {}) {
  const home = mkdtempSync(join(tmpdir(), 'orchester-mcp-'));
  const env = { HOME: home, USERPROFILE: home, SystemRoot: process.env.SystemRoot, ...keys };
  if (collaborators) {
    env.ORCHESTER_CONFIG = join(home, 'providers.json');
    writeFileSync(env.ORCHESTER_CONFIG, JSON.stringify({ collaborators }));
  }
  const child = spawn(process.execPath, [join(import.meta.dirname, '..', 'server.mjs')], {
    cwd: home, env, timeout: 15000, windowsHide: true,
  });
  const closed = once(child, 'close');
  let stderr = '';
  child.stderr.on('data', chunk => { stderr += chunk; });
  t.after(async () => {
    child.stdin.end();
    const [code] = await closed;
    rmSync(home, { recursive: true, force: true });
    assert.equal(stderr, '');
    assert.equal(code, 0);
  });

  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const send = message => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\r\n');
  async function read() {
    const { value } = await lines.next();
    assert.ok(value, 'server exited before responding');
    for (const secret of Object.values(keys)) assert.ok(!value.includes(secret));
    return JSON.parse(value);
  }
  let next = 0;
  async function rpc(method, params) {
    const id = ++next;
    send({ id, method, params });
    const message = await read();
    assert.equal(message.jsonrpc, '2.0');
    assert.equal(message.id, id);
    return message;
  }
  async function call(name, args = {}) {
    const { result, error } = await rpc('tools/call', { name, arguments: args });
    assert.equal(error, undefined);
    const data = JSON.parse(result.content[0].text);
    assert.deepEqual(data, result.structuredContent);
    assert.equal(result.isError, Boolean(data.error && !data.jobId));
    return data;
  }
  async function result(jobId) {
    for (let i = 0; i < 400; i++) {
      const job = await call('get_result', { jobId });
      if (job.status !== 'running') return job;
      await delay(10);
    }
    assert.fail('job did not finish');
  }

  const init = await rpc('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  assert.equal(init.result.protocolVersion, '2025-11-25');
  assert.deepEqual(init.result.capabilities, { tools: {} });
  send({ method: 'notifications/initialized' });
  return { call, rpc, result, send, read, stdin: child.stdin };
}

const request = { alias: 'mock-reviewer', task: '请审稿', material: '选段一\n数字 42' };

test('stdio discovery and deterministic local jobs with separate provenance', async t => {
  const { call, rpc, result } = await client(t);
  const { tools } = (await rpc('tools/list')).result;
  assert.deepEqual(tools.map(tool => tool.name),
    ['list_collaborators', 'delegate', 'get_progress', 'get_result', 'cancel']);
  assert.ok(tools.every(tool => !tool.inputSchema.additionalProperties));
  const { collaborators } = await call('list_collaborators');
  assert.deepEqual(collaborators.map(c => c.alias), ['mock-author', 'mock-reviewer']);
  assert.ok(collaborators.every(c => c.simulated));
  const a = await call('delegate', { ...request, alias: 'mock-author' });
  const b = await call('delegate', request);
  assert.equal(a.status, 'running');
  assert.notEqual(a.jobId, b.jobId);
  assert.match(a.inputVersion, /^sha256:[0-9a-f]{64}$/);
  assert.equal(a.inputVersion, b.inputVersion);
  const author = await result(a.jobId);
  const review = await result(b.jobId);
  assert.match(author.output, /本地模拟作者/);
  assert.match(review.output, /本地模拟审稿/);
  assert.equal(review.status, 'succeeded');
  assert.equal(review.usage.source, 'simulated');
  assert.equal(review.untrusted, true);
  assert.equal((await call('get_progress', { jobId: b.jobId })).output, undefined);
  assert.equal((await call('cancel', { jobId: b.jobId })).status, 'succeeded');
  assert.equal((await result((await call('delegate', request)).jobId)).output, review.output);
});

test('only allowlisted calls and arguments are accepted, oversized lines resync', async t => {
  const { call, rpc, send, read, stdin } = await client(t);
  stdin.write('{\n' + 'x'.repeat(280000) + '\n');
  assert.equal((await read()).error.code, -32700);
  assert.equal((await read()).error.code, -32600);
  send({ method: 'tools/call', params: { name: 'delegate', arguments: request } });
  assert.deepEqual((await rpc('ping')).result, {});
  assert.equal((await rpc('resources/read')).error.code, -32601);
  assert.equal((await rpc('tools/call', { name: 'shell' })).error.code, -32602);
  for (const bad of [
    { endpoint: 'http://127.0.0.1:80' }, { apiKey: 'secret' }, { key: 'secret' },
    { file: 'example' }, { command: 'test' }, { task: '' }, { task: 'x'.repeat(4097) },
    { material: 'x'.repeat(32769) }, { inputVersion: 1 },
  ]) assert.equal((await call('delegate', { ...request, ...bad })).error, 'invalid_arguments');
  assert.equal((await call('delegate', { ...request, alias: 'other' })).error, 'unknown_alias');
  assert.equal((await call('get_result', { jobId: 'unknown' })).error, 'unknown_job');
});

test('invalid config does not echo secrets or fall back to mocks', async t => {
  const { call } = await client(t, { test: { apiKey: 'sensitive' } });
  assert.deepEqual(await call('list_collaborators'), { error: 'invalid_config' });
  assert.deepEqual(await call('delegate', request), { error: 'invalid_config' });
});
