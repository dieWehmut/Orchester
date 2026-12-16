import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { on, once } from 'node:events';
import { createServer } from 'node:http';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

async function client(t, collaborators, keys = {}, protocolVersion = '2025-11-25') {
  const home = mkdtempSync(join(tmpdir(), 'orchester-mcp-'));
  const env = { HOME: home, USERPROFILE: home, LOCALAPPDATA: home, SystemRoot: process.env.SystemRoot, ...keys };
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
    if (protocolVersion >= '2025-06-18') assert.deepEqual(data, result.structuredContent);
    else assert.equal(result.structuredContent, undefined);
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

  assert.equal((await rpc('server/discover', {})).error.code, -32601);
  const init = await rpc('initialize', { protocolVersion, capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  assert.equal(init.result.protocolVersion, protocolVersion);
  assert.deepEqual(init.result.capabilities, { tools: {}, resources: {} });
  assert.deepEqual(init.result.serverInfo, { name: 'orchester', version: '0.4.0' });
  send({ method: 'notifications/initialized' });
  return { call, rpc, result, send, read, home, stdin: child.stdin };
}

const request = { alias: 'mock-reviewer', task: '请审稿', material: '选段一\n数字 42' };

test('one picker resource, app-only polling and explicit preferences without chat creation', async t => {
  const { rpc, call } = await client(t);
  const { tools } = (await rpc('tools/list')).result;
  const { resources } = (await rpc('resources/list')).result;
  assert.equal(resources.length, 1);
  const [{ uri, mimeType }] = resources;
  assert.match(uri, /^ui:\/\/orchester\//);
  assert.equal(mimeType, 'text/html;profile=mcp-app');
  assert.deepEqual(tools.filter(t => t._meta?.ui.resourceUri).map(t => t.name), ['model_picker']);
  const picker = tools.find(t => t.name === 'model_picker');
  assert.equal(picker._meta.ui.resourceUri, uri);
  assert.equal(picker.annotations.readOnlyHint, true);
  assert.deepEqual(tools.find(t => t.name === 'refresh_model_picker')._meta.ui, { visibility: ['app'] });
  assert.deepEqual(tools.find(t => t.name === 'delegate').inputSchema.required, ['task', 'material']);
  for (const name of ['set_collaborator', 'clear_collaborator']) {
    const tool = tools.find(t => t.name === name);
    assert.equal(tool.annotations.readOnlyHint, false);
    assert.equal(tool.annotations.openWorldHint, false);
  }
  const read = name => readFileSync(join(import.meta.dirname, '..', name), 'utf8');
  assert.equal(JSON.parse(read('.codex-plugin/plugin.json')).version, '0.4.0');
  const config = JSON.parse(read('.mcp.json')).mcpServers.orchester;
  assert.equal(config.tools.set_collaborator.approval_mode, 'prompt');
  assert.equal(config.tools.clear_collaborator.approval_mode, 'prompt');
  assert.equal(config.tools.delegate.approval_mode, 'prompt');
  const { contents } = (await rpc('resources/read', { uri })).result;
  assert.equal(contents.length, 1);
  assert.equal(contents[0].uri, uri);
  assert.equal(contents[0].mimeType, mimeType);
  assert.equal(contents[0].text, read('model-picker.html'));
  assert.deepEqual(contents[0]._meta.ui.csp, { connectDomains: [], resourceDomains: [] });
  assert.deepEqual((await rpc('resources/templates/list')).result.resourceTemplates, []);
  assert.equal((await rpc('resources/read', { uri, path: '/file' })).error.code, -32602);
  assert.equal((await rpc('resources/read', { uri: 'file:///private' })).error.code, -32002);
  assert.deepEqual((await call('model_picker')).models, []);
  assert.equal((await rpc('tools/call', { name: 'open_model_chat', arguments: {} })).error.code, -32602);
  assert.doesNotMatch(contents[0].text, /open_model_chat|新建聊天/);
});

test('stdio discovery and deterministic local jobs with separate provenance', async t => {
  const { call, rpc, result } = await client(t);
  const { tools } = (await rpc('tools/list')).result;
  assert.deepEqual(tools.map(tool => tool.name),
    ['list_collaborators', 'delegate', 'get_progress', 'get_result', 'cancel',
      'model_picker', 'refresh_model_picker', 'set_collaborator', 'clear_collaborator']);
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

test('JSON-RPC batches run per item, drop notifications and enforce a bounded size', async t => {
  const { rpc, read, stdin } = await client(t);
  const write = messages => stdin.write(JSON.stringify(messages) + '\r\n');
  write([
    { jsonrpc: '2.0', id: 'ping', method: 'ping' },
    { jsonrpc: '2.0', method: 'notifications/initialized' },
    { jsonrpc: '2.0', id: 7, method: 'tools/call', params: { name: 'list_collaborators', arguments: {} } },
    { jsonrpc: '2.0', id: 8, method: 'resources/list' },
  ]);
  const batch = await read();
  assert.deepEqual(batch.map(message => message.id), ['ping', 7, 8]);
  assert.deepEqual(batch[0], { jsonrpc: '2.0', id: 'ping', result: {} });
  assert.equal(JSON.parse(batch[1].result.content[0].text).collaborators.length, 2);
  assert.equal(batch[2].result.resources.length, 1);

  // An all-notification batch produces no response at all.
  write([{ jsonrpc: '2.0', method: 'notifications/initialized' }]);
  assert.deepEqual((await rpc('ping')).result, {});

  // Invalid elements get individual errors without discarding valid items.
  write([
    null,
    { jsonrpc: '2.0', id: 1, method: 'ping' },
    { jsonrpc: '2.0', id: 2, method: 3 },
  ]);
  const mixed = await read();
  assert.deepEqual(mixed.map(message => message.id), [null, 1, null]);
  assert.equal(mixed[0].error.code, -32600);
  assert.deepEqual(mixed[1], { jsonrpc: '2.0', id: 1, result: {} });
  assert.equal(mixed[2].error.code, -32600);

  write([]);
  const empty = await read();
  assert.equal(Array.isArray(empty), false);
  assert.equal(empty.id, null);
  assert.equal(empty.error.code, -32600);

  const full = Array.from({ length: 50 }, (_, id) => ({ jsonrpc: '2.0', id, method: 'ping' }));
  write(full);
  const replies = await read();
  assert.equal(replies.length, 50);
  assert.deepEqual(replies.map(message => message.id), full.map(message => message.id));

  write(Array.from({ length: 51 }, (_, id) => ({ jsonrpc: '2.0', id, method: 'ping' })));
  const oversized = await read();
  assert.equal(Array.isArray(oversized), false);
  assert.equal(oversized.id, null);
  assert.equal(oversized.error.code, -32600);
  assert.deepEqual((await rpc('ping')).result, {});
});

test('only allowlisted calls and arguments are accepted, oversized lines resync', async t => {
  const { call, rpc, send, read, stdin } = await client(t);
  stdin.write('{\n' + 'x'.repeat(280000) + '\n');
  assert.equal((await read()).error.code, -32700);
  assert.equal((await read()).error.code, -32600);
  send({ method: 'tools/call', params: { name: 'delegate', arguments: request } });
  assert.deepEqual((await rpc('ping')).result, {});
  assert.equal((await rpc('resources/read')).error.code, -32602);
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

const keys = { ORCHESTER_A_KEY: 'fake-A-secret', ORCHESTER_B_KEY: 'fake-B-secret' };

async function endpoint(t, id, protocol) {
  const server = createServer();
  const requests = on(server, 'request', { signal: AbortSignal.timeout(5000) });
  let count = 0;
  server.on('request', () => count++);
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => {
    requests.return();
    server.close();
    server.closeAllConnections();
  });
  const path = { openai: '/v1/chat/completions', anthropic: '/v1/messages', responses: '/v1/responses' }[protocol];
  const config = {
    endpoint: 'http://127.0.0.1:' + server.address().port + path, protocol,
    role: 'role-' + id, provider: 'provider-' + id, model: 'same-model',
    apiKeyEnv: 'ORCHESTER_' + id + '_KEY', maxTokens: 123, timeoutMs: 3000,
  };
  async function receive() {
    const { value: [req, res] } = await requests.next();
    assert.equal(req.method, 'POST');
    assert.equal(req.url, path);
    req.setEncoding('utf8');
    let raw = '';
    for await (const chunk of req) raw += chunk;
    return { res, headers: req.headers, body: JSON.parse(raw) };
  }
  return { config, receive, count: () => count };
}

function expectedBody({ task, material }) {
  return {
    model: 'same-model', max_tokens: 123, stream: false,
    messages: [{ role: 'user', content: JSON.stringify({ task, material }) }],
  };
}

test('standalone picker hot-reloads the file, persists an exact selection and delegates only approved text', async t => {
  const a = await endpoint(t, 'A', 'responses');
  const b = await endpoint(t, 'B', 'openai');
  const { call, home, result, send } = await client(t, { test: { invalid: 'hidden' } }, keys, '2025-03-26');
  const file = join(home, 'providers.json');
  const pref = join(home, '.orchester', 'collaborator.json');
  const save = entry => writeFileSync(file, JSON.stringify({ collaborators: { review: entry } }));
  const input = { task: 'check', material: 'this paragraph' };
  assert.deepEqual(await call('model_picker'), { error: 'invalid_config' });
  save(a.config);
  const menu = await call('refresh_model_picker');
  assert.equal(menu.models.length, 1);
  const [{ model, source, alias, available }] = menu.models;
  assert.match(model, /^[a-f0-9]{64}$/);
  assert.equal(source, 'standalone');
  assert.equal(available, true);
  assert.doesNotMatch(JSON.stringify(menu), /ORCHESTER_|\/v1\/responses/);
  assert.deepEqual(await call('delegate', input), { error: 'selection_required' });
  send({ method: 'tools/call', params: { name: 'set_collaborator', arguments: { model } } });
  assert.equal((await call('model_picker')).selected, null);
  const choice = { source, alias, model_id: model };
  assert.deepEqual(await call('set_collaborator', { model }), { selected: true, ...choice });
  assert.deepEqual(JSON.parse(readFileSync(pref)), { version: 1, ...choice });
  assert.deepEqual((await call('list_collaborators')).selected, choice);
  assert.equal(a.count() + b.count(), 0);
  const job = await call('delegate', input);
  const { body, res } = await a.receive();
  assert.deepEqual(JSON.parse(body.input), input);
  save(b.config);
  const after = await call('refresh_model_picker');
  assert.equal(after.selected, null);
  assert.equal(after.staleSelection, true);
  assert.notEqual(after.models[0].model, model);
  assert.deepEqual(await call('set_collaborator', { model }), { error: 'stale_selection' });
  assert.deepEqual(await call('delegate', input), { error: 'stale_selection' });
  assert.deepEqual(await call('delegate', { alias, ...input }), { error: 'stale_selection' });
  assert.equal(b.count(), 0);
  writeFileSync(file, 'invalid UTF-8 or JSON');
  assert.deepEqual(await call('delegate', input), { error: 'invalid_config' });
  res.end(JSON.stringify({ output: [{ type: 'message', content: [{ type: 'output_text', text: 'done' }] }] }));
  assert.equal((await result(job.jobId)).output, 'done');
  assert.deepEqual(await call('clear_collaborator'), { cleared: true });
  save(b.config);
  assert.equal((await call('list_collaborators')).selected, null);
  assert.deepEqual(await call('delegate', input), { error: 'selection_required' });
  assert.equal(a.count(), 1);
  assert.equal(b.count(), 0);
});

test('external choices are re-read and exact source, alias and model id must all match', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const { call, home } = await client(t, { review: a.config }, keys);
  const [{ model }] = (await call('model_picker')).models;
  await call('set_collaborator', { model });
  const pref = join(home, '.orchester', 'collaborator.json');
  const saved = JSON.parse(readFileSync(pref));
  for (const change of [{ source: 'desktop' }, { alias: 'other' }, { model_id: 'c'.repeat(64) },
    { version: 2 }, { key: keys.ORCHESTER_A_KEY }]) {
    writeFileSync(pref, JSON.stringify({ ...saved, ...change }));
    const menu = await call('refresh_model_picker');
    assert.equal(menu.selected, null);
    assert.equal(menu.staleSelection, true);
    assert.deepEqual(await call('delegate', { task: 'task', material: 'approved' }), { error: 'stale_selection' });
  }
  assert.equal(a.count(), 0);
});

test('never echo or forward plugin credentials hidden in labels, user fields or cross-provider replies', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const secret = keys.ORCHESTER_B_KEY;
  const { call, home, result } = await client(t, { a: { ...a.config, role: secret } }, keys);
  assert.deepEqual(await call('model_picker'), { error: 'invalid_config' });
  assert.deepEqual(await call('list_collaborators'), { error: 'invalid_config' });
  writeFileSync(join(home, 'providers.json'), JSON.stringify({ collaborators: { a: a.config } }));
  await call('list_collaborators');
  for (const field of ['task', 'material', 'inputVersion']) {
    assert.deepEqual(await call('delegate', { ...request, alias: 'a', [field]: 'text ' + secret }),
      { error: 'invalid_arguments' });
  }
  assert.equal(a.count(), 0);
  const job = await call('delegate', { ...request, alias: 'a' });
  (await a.receive()).res.end(JSON.stringify({ choices: [{ message: { content: 'text ' + secret } }] }));
  assert.equal((await result(job.jobId)).error, 'invalid_response');
});

test('short configured keys are usable and never echoed or accepted in labels, arguments or replies', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const b = await endpoint(t, 'B', 'anthropic');
  const shortKeys = { ORCHESTER_A_KEY: 'z9Q', ORCHESTER_B_KEY: 'K4!m' };
  const secret = shortKeys.ORCHESTER_B_KEY;
  const { call, home, result } = await client(
    t, { a: { ...a.config, role: 'role-' + secret } }, shortKeys);
  assert.deepEqual(await call('list_collaborators'), { error: 'invalid_config' });
  assert.deepEqual(await call('model_picker'), { error: 'invalid_config' });
  writeFileSync(join(home, 'providers.json'), JSON.stringify({ collaborators: { a: a.config, b: b.config } }));
  const inventory = await call('list_collaborators');
  assert.deepEqual(inventory.collaborators.map(c => c.keyConfigured), [true, true]);
  assert.doesNotMatch(JSON.stringify(inventory), /z9Q|K4!m/);
  for (const field of ['task', 'material', 'inputVersion']) {
    for (const key of Object.values(shortKeys)) {
      assert.deepEqual(await call('delegate', { ...request, alias: 'a', [field]: 'text ' + key }),
        { error: 'invalid_arguments' });
    }
  }
  assert.equal(a.count(), 0);
  const job = await call('delegate', { ...request, alias: 'a' });
  const first = await a.receive();
  assert.equal(first.headers.authorization, 'Bearer ' + shortKeys.ORCHESTER_A_KEY);
  first.res.end(JSON.stringify({ choices: [{ message: { content: 'review ' + secret + ' end' } }] }));
  const failed = await result(job.jobId);
  assert.equal(failed.status, 'failed');
  assert.equal(failed.error, 'invalid_response');
  assert.equal(failed.output, undefined);
  assert.equal(b.count(), 0);
  const ok = await call('delegate', { ...request, alias: 'b' });
  const second = await b.receive();
  assert.equal(second.headers['x-api-key'], shortKeys.ORCHESTER_B_KEY);
  second.res.end(JSON.stringify({ content: [{ type: 'text', text: '正常输出' }] }));
  const done = await result(ok.jobId);
  assert.equal(done.status, 'succeeded');
  assert.equal(done.output, '正常输出');
  assert.equal(a.count(), 1);
  assert.equal(b.count(), 1);
});

test('Responses sends only approved input and reads message text and usage in order', async t => {
  const a = await endpoint(t, 'A', 'responses');
  const { call, result } = await client(t, { a: a.config }, keys);
  const input = { ...request, alias: 'a', inputVersion: 'local-only' };
  const job = await call('delegate', input);
  assert.equal(job.protocol, 'responses');
  const { res, headers, body } = await a.receive();
  assert.equal(headers.authorization, 'Bearer ' + keys.ORCHESTER_A_KEY);
  assert.equal(headers['x-api-key'], undefined);
  assert.equal(headers['anthropic-version'], undefined);
  assert.deepEqual(body, {
    model: 'same-model', max_output_tokens: 123, stream: false, store: false,
    input: JSON.stringify({ task: input.task, material: input.material }),
  });
  res.end(JSON.stringify({
    status: 'completed', error: null, incomplete_details: null,
    output: [
      { type: 'reasoning', summary: [{ type: 'summary_text', text: 'private' }] },
      { type: 'message', role: 'assistant', status: 'completed', content: [
        { type: 'output_text', text: '审稿' }, { type: 'output_text', text: '意见' },
      ] },
      { type: 'function_call', arguments: 'ignore', content: [{ type: 'output_text', text: 'tool' }] },
      { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: '。' }] },
    ],
    usage: { input_tokens: 19, output_tokens: 8, output_tokens_details: { reasoning_tokens: 2 } },
  }));
  const done = await result(job.jobId);
  assert.equal(done.status, 'succeeded');
  assert.equal(done.output, '审稿意见。');
  assert.equal(done.truncated, false);
  assert.deepEqual(done.usage, { source: 'provider', inputTokens: 19, outputTokens: 8 });
  assert.equal(a.count(), 1);
});

test('Responses keeps token-limited text and isolates credentials and material from concurrent chat', async t => {
  const a = await endpoint(t, 'A', 'responses');
  const b = await endpoint(t, 'B', 'openai');
  const { call, result } = await client(t, { a: a.config, b: b.config }, keys);
  const inputA = { task: 'review', material: 'for A only' };
  const inputB = { task: 'edit', material: 'for B only' };
  const jobA = await call('delegate', { alias: 'a', ...inputA });
  const jobB = await call('delegate', { alias: 'b', ...inputB });
  const first = await a.receive();
  const second = await b.receive();
  assert.equal(first.headers.authorization, 'Bearer ' + keys.ORCHESTER_A_KEY);
  assert.equal(second.headers.authorization, 'Bearer ' + keys.ORCHESTER_B_KEY);
  assert.ok(!JSON.stringify(first.headers).includes(keys.ORCHESTER_B_KEY));
  assert.ok(!JSON.stringify(second.headers).includes(keys.ORCHESTER_A_KEY));
  assert.equal(first.body.input, JSON.stringify(inputA));
  assert.deepEqual(second.body, expectedBody(inputB));

  second.res.end(JSON.stringify({ choices: [{ message: { content: 'B' }, finish_reason: 'length' }] }));
  first.res.end(JSON.stringify({
    status: 'incomplete', incomplete_details: { reason: 'max_output_tokens' },
    output: [{ type: 'message', status: 'incomplete', content: [{ type: 'output_text', text: 'partial A' }] }],
    usage: { input_tokens: 0, output_tokens: -1, completion_tokens: 99 },
  }));
  const partial = await result(jobA.jobId);
  assert.equal(partial.status, 'succeeded');
  assert.equal(partial.output, 'partial A');
  assert.equal(partial.truncated, true);
  assert.deepEqual(partial.usage, { source: 'provider', inputTokens: 0, outputTokens: null });
  const chat = await result(jobB.jobId);
  assert.equal(chat.output, 'B');
  assert.equal(chat.truncated, true);
});

test('Responses rejects failed, filtered, refused, malformed or secret-bearing output', async t => {
  const a = await endpoint(t, 'A', 'responses');
  const { call, result } = await client(t, { a: a.config }, keys);
  const secret = keys.ORCHESTER_A_KEY;
  const text = value => ({ type: 'output_text', text: value });
  const message = (...content) => ({ type: 'message', role: 'assistant', content });
  const output = [message(text('private draft'))];
  const invalid = [
    ...['failed', 'cancelled', 'queued', 'in_progress'].map(status => ({ status, output })),
    { status: 'completed', error: { message: secret }, output },
    { status: 'incomplete', incomplete_details: { reason: 'content_filter' }, output },
    { status: 'incomplete', incomplete_details: { reason: 'max_output_tokens' }, output: [] },
    { output: [...output, message({ type: 'refusal', refusal: secret })] },
    { output: [message(text('Bearer ' + secret))] },
    { output: [message(text(secret.slice(0, 4)), text(secret.slice(4)))] },
    { output: [message(text('  '))] },
    { output: [message(text(123))] },
    { output: [{ type: 'message', content: 'private draft' }] },
    { output: [{ ...output[0], status: 'in_progress' }] },
    { output: [{ ...output[0], role: 'user' }] },
    { output: [{ type: 'reasoning' }, { type: 'function_call' }], output_text: 'private draft' },
    { choices: [{ message: { content: 'private draft' } }] },
  ];
  const cases = [
    ...invalid.map(reply => ['invalid_response', res => res.end(JSON.stringify(reply))]),
    ['invalid_response', res => res.end('not JSON ' + secret)],
    ['provider_http_429', res => res.writeHead(429).end(secret)],
    ['output_too_large', res => res.end(JSON.stringify({ output: [message(text('x'.repeat(16384)), text('y'))] }))],
  ];
  for (const [code, respond] of cases) {
    const job = await call('delegate', { ...request, alias: 'a' });
    respond((await a.receive()).res);
    const failed = await result(job.jobId);
    assert.equal(failed.status, 'failed');
    assert.equal(failed.error, code);
    assert.equal(failed.output, undefined);
    assert.doesNotMatch(JSON.stringify(failed), /private draft/);
  }
  assert.equal(a.count(), cases.length);
});

test('overlapping HTTP jobs isolate credentials and material, only B is explicitly retried', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const b = await endpoint(t, 'B', 'anthropic');
  const { call, result } = await client(t, { a: a.config, b: b.config }, keys);
  const inputA = { alias: 'a', task: '改写', material: '仅给 A 的材料', inputVersion: 'draft-1' };
  const inputB = { alias: 'b', task: '评审', material: '仅给 B 的材料', inputVersion: 'draft-2' };
  const jobA = await call('delegate', inputA);
  const jobB = await call('delegate', inputB);
  // Both servers must have the complete body before either sends a response.
  const first = await a.receive();
  const second = await b.receive();
  assert.deepEqual(first.body, expectedBody(inputA));
  assert.deepEqual(second.body, expectedBody(inputB));
  assert.equal(first.headers.authorization, 'Bearer ' + keys.ORCHESTER_A_KEY);
  assert.equal(first.headers['x-api-key'], undefined);
  assert.equal(second.headers.authorization, undefined);
  assert.equal(second.headers['x-api-key'], keys.ORCHESTER_B_KEY);
  assert.equal(second.headers['anthropic-version'], '2023-06-01');

  second.res.writeHead(503, { 'retry-after': '0' }).end(keys.ORCHESTER_B_KEY + ' private details');
  const failed = await result(jobB.jobId);
  assert.equal(failed.status, 'failed');
  assert.equal(failed.error, 'provider_http_503');
  assert.doesNotMatch(JSON.stringify(failed), /private details/);
  assert.equal((await call('get_progress', { jobId: jobA.jobId })).status, 'running');
  first.res.end(JSON.stringify({
    choices: [{ message: { content: 'A output' } }], usage: { prompt_tokens: 11, completion_tokens: 7 },
  }));
  const done = await result(jobA.jobId);
  assert.equal(done.output, 'A output');
  assert.equal(done.inputVersion, 'draft-1');
  assert.equal(done.provider, 'provider-A');
  assert.equal(done.role, 'role-A');
  assert.deepEqual(done.usage, { source: 'provider', inputTokens: 11, outputTokens: 7 });
  assert.equal(b.count(), 1);

  const retry = await call('delegate', inputB);
  assert.notEqual(retry.jobId, jobB.jobId);
  const third = await b.receive();
  assert.deepEqual(third.body, second.body);
  assert.equal(third.headers['x-api-key'], keys.ORCHESTER_B_KEY);
  third.res.end(JSON.stringify({
    content: [{ type: 'tool_use', name: 'ignore-me' }, { type: 'text', text: 'B output' }],
    usage: { input_tokens: 22, output_tokens: 8 },
  }));
  const reviewed = await result(retry.jobId);
  assert.equal(reviewed.output, 'B output');
  assert.equal(reviewed.untrusted, true);
  assert.equal(reviewed.provider, 'provider-B');
  assert.equal(reviewed.inputVersion, 'draft-2');
  assert.equal(reviewed.model, done.model);
  assert.deepEqual(reviewed.usage, { source: 'provider', inputTokens: 22, outputTokens: 8 });
  assert.deepEqual(await result(jobA.jobId), done);
  assert.deepEqual(await result(jobB.jobId), failed);
  assert.equal(a.count(), 1);
  assert.equal(b.count(), 2);
});

test('cancel and timeout close real HTTP connections, keeping terminal states stable', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const { call, result } = await client(t, {
    a: a.config, short: { ...a.config, timeoutMs: 300 },
  }, keys);
  const first = await call('delegate', { ...request, alias: 'a' });
  const { res } = await a.receive();
  const closed = once(res, 'close', { signal: AbortSignal.timeout(3000) });
  const cancelled = await call('cancel', { jobId: first.jobId });
  assert.equal(cancelled.status, 'cancelled');
  await closed;

  const second = await call('delegate', { ...request, alias: 'short' });
  const slow = await a.receive();
  const timedOut = once(slow.res, 'close', { signal: AbortSignal.timeout(3000) });
  slow.res.write('{"choices":');
  await timedOut;
  assert.equal((await result(second.jobId)).status, 'timed_out');
  assert.deepEqual(await result(first.jobId), cancelled);
  assert.equal(a.count(), 2);
});

test('no redirects, key echoes, raw errors or unbounded provider responses', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const b = await endpoint(t, 'B', 'anthropic');
  const { call, result } = await client(t, { a: a.config, b: b.config }, { ORCHESTER_A_KEY: keys.ORCHESTER_A_KEY });
  const inventory = await call('list_collaborators');
  assert.deepEqual(inventory.collaborators.map(c => c.keyConfigured), [true, false]);
  assert.equal(a.count() + b.count(), 0);
  const missing = await call('delegate', { ...request, alias: 'b' });
  assert.equal((await result(missing.jobId)).error, 'missing_or_invalid_key');
  const reply = content => JSON.stringify({ choices: [{ message: { content } }] });
  const cases = [
    ['redirect_refused', res => res.writeHead(307, { location: b.config.endpoint }).end()],
    ['invalid_response', res => res.end('not JSON ' + keys.ORCHESTER_A_KEY)],
    ['invalid_response', res => res.end(reply(keys.ORCHESTER_A_KEY))],
    ['invalid_response', res => res.end(JSON.stringify({ error: 'bad' }))],
    ['output_too_large', res => res.end(reply('x'.repeat(16385)))],
    ['response_too_large', res => res.end(reply('x'.repeat(270000)))],
  ];
  for (const [code, respond] of cases) {
    const job = await call('delegate', { ...request, alias: 'a' });
    respond((await a.receive()).res);
    const failed = await result(job.jobId);
    assert.equal(failed.status, 'failed');
    assert.equal(failed.error, code);
    assert.equal(failed.output, undefined);
  }
  assert.equal(a.count(), cases.length);
  assert.equal(b.count(), 0);
});

test('saturation rejects excess work and history eviction preserves running jobs', async t => {
  const a = await endpoint(t, 'A', 'openai');
  const b = await endpoint(t, 'B', 'anthropic');
  const { call, result } = await client(t, { a: a.config, b: b.config }, { ORCHESTER_A_KEY: keys.ORCHESTER_A_KEY });
  const { maxConcurrent, maxJobs } = await call('list_collaborators');
  const active = [];
  for (let i = 0; i < maxConcurrent; i++) {
    active.push(await call('delegate', { ...request, alias: 'a' }));
    await a.receive();
  }
  assert.equal((await call('delegate', { ...request, alias: 'a' })).error, 'busy');
  assert.equal(a.count(), maxConcurrent);
  const cancelled = active.pop();
  await call('cancel', { jobId: cancelled.jobId });
  for (let i = 0; i < maxJobs; i++) {
    const job = await call('delegate', { ...request, alias: 'b' });
    assert.equal((await result(job.jobId)).status, 'failed');
  }
  assert.equal((await result(cancelled.jobId)).error, 'unknown_job');
  for (const { jobId } of active) {
    assert.equal((await call('get_progress', { jobId })).status, 'running');
    assert.equal((await call('cancel', { jobId })).status, 'cancelled');
  }
  assert.equal(b.count(), 0);
});
