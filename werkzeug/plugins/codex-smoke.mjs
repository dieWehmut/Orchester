// Run with Node 24 and CODEX_BIN pointing at a native Codex executable.
// Only temporary state and loopback providers. Never start a model turn.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync, readFileSync } from 'node:fs';
import http from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

const root = resolve(import.meta.dirname, '../..');
const codex = process.env.CODEX_BIN || 'codex';

async function host(t, env, cleanup) {
  const options = { cwd: env.CODEX_HOME, env, windowsHide: true, timeout: 30000 };
  const cli = (...args) => JSON.parse(execFileSync(codex, [...args, '--json'], options));
  assert.equal(cli('plugin', 'marketplace', 'add', root).marketplaceName, 'orchester-local');
  const installed = cli('plugin', 'add', 'orchester@orchester-local');
  assert.equal(installed.pluginId, 'orchester@orchester-local');
  const settings = join(env.CODEX_HOME, 'config.toml');
  const baseline = readFileSync(settings, 'utf8');

  const child = spawn(codex, ['app-server', '--stdio'], { ...options, stdio: ['pipe', 'pipe', 'inherit'] });
  const closed = once(child, 'close');
  cleanup.push(async () => {
    child.stdin.end();
    const kill = setTimeout(() => child.kill(), 3000);
    await closed;
    clearTimeout(kill);
    assert.equal(readFileSync(settings, 'utf8'), baseline, 'plugin calls changed the host config');
  });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let id = 0;
  const send = data => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...data }) + '\n');
  async function rpc(method, params) {
    send({ method, params, id: ++id });
    for (;;) {
      const { value } = await lines.next();
      assert.ok(value, 'app-server exited during ' + method);
      const response = JSON.parse(value);
      if (response.id === undefined) continue;
      assert.equal(response.method, undefined, 'unexpected request from host');
      assert.equal(response.id, id);
      assert.equal(response.error, undefined);
      return response.result;
    }
  }
  const info = await rpc('initialize', {
    clientInfo: { name: 'orchester_smoke', version: '0.4.0' }, capabilities: { experimentalApi: true },
  });
  t.diagnostic(info.userAgent);
  send({ method: 'initialized' });
  const { marketplaces } = await rpc('plugin/installed', {});
  assert.ok(marketplaces.some(m => m.plugins.some(p =>
    p.id === installed.pluginId && p.installed && p.enabled)));
  const skills = await rpc('skills/list', { cwds: [env.CODEX_HOME], forceReload: true });
  const names = skills.data[0].skills.filter(s => s.enabled).map(s => s.name);
  for (const name of ['orchester:delegate', 'orchester:model-picker']) {
    assert.ok(names.includes(name), `missing ${name} among ${names.join(', ')}`);
  }
  const { thread } = await rpc('thread/start', {
    cwd: env.CODEX_HOME, ephemeral: true, sandbox: 'read-only', approvalPolicy: 'never',
  });
  const threadId = thread.id;
  const { data } = await rpc('mcpServerStatus/list', { threadId, detail: 'full' });
  const server = data.find(s => s.name === 'orchester');
  assert.deepEqual(Object.keys(server.tools).sort(),
    ['cancel', 'clear_collaborator', 'delegate', 'get_progress', 'get_result', 'list_collaborators',
      'model_picker', 'refresh_model_picker', 'set_collaborator']);
  const uri = server.tools.model_picker._meta.ui.resourceUri;
  assert.match(uri, /^ui:\/\/orchester\//);
  assert.deepEqual(server.tools.refresh_model_picker._meta.ui, { visibility: ['app'] });
  assert.deepEqual(server.tools.delegate.inputSchema.required, ['task', 'material']);
  assert.equal(server.tools.open_model_chat, undefined);
  assert.equal(server.resources.length, 1);
  assert.equal(server.resources[0].uri, uri);
  const { contents } = await rpc('mcpServer/resource/read', { threadId, server: server.name, uri });
  assert.equal(contents[0].mimeType, 'text/html;profile=mcp-app');
  assert.equal(contents[0].text, readFileSync(join(root, 'plugins/orchester/model-picker.html'), 'utf8'));
  const picker = await rpc('mcpServer/tool/call', {
    threadId, server: server.name, tool: 'model_picker', arguments: {},
  });
  assert.ok(!picker.isError);
  assert.deepEqual(JSON.parse(picker.content[0].text).models.map(m => m.alias), ['A', 'B']);
  return async (tool, args = {}) => {
    const reply = await rpc('mcpServer/tool/call', {
      threadId, server: server.name, tool, arguments: args,
    });
    assert.ok(!reply.isError);
    assert.doesNotMatch(JSON.stringify(reply), /fake-key-/);
    return reply.structuredContent ?? JSON.parse(reply.content[0].text);
  };
}

test('installed plugin serves a picker and delegates in one ephemeral Codex thread, retrying only B', async t => {
  const cleanup = [];
  t.after(async () => {
    const errors = [];
    for (const dispose of cleanup.reverse()) {
      try { await dispose(); } catch (error) { errors.push(error); }
    }
    if (errors.length) throw new AggregateError(errors, 'cleanup failed');
  });
  const home = mkdtempSync(join(tmpdir(), 'orchester-codex-'));
  const temp = join(home, 'temp');
  mkdirSync(temp);
  cleanup.push(() => rmSync(home, { recursive: true, force: true, maxRetries: 3 }));
  const env = {
    CODEX_HOME: home, HOME: home, USERPROFILE: home, PATH: process.env.PATH,
    SystemRoot: process.env.SystemRoot, TEMP: temp, TMP: temp, TMPDIR: temp, LOCALAPPDATA: home, APPDATA: home,
    HTTP_PROXY: 'http://127.0.0.1:1', HTTPS_PROXY: 'http://127.0.0.1:1', NO_PROXY: 'localhost,127.0.0.1',
    ORCHESTER_CONFIG: join(home, 'providers.json'),
    ORCHESTER_SLOT1_KEY: 'fake-key-A', ORCHESTER_SLOT2_KEY: 'fake-key-B',
  };
  // Some builds preconnect when a thread starts. Keep even those probes on
  // loopback and fail if selecting a collaborator causes a primary model turn.
  let primaryTurns = 0;
  const primary = http.createServer((req, res) => {
    if (req.method === 'POST') primaryTurns++;
    res.writeHead(200, { 'content-type': 'application/json' }).end('{"models":[]}');
  });
  primary.listen(0, '127.0.0.1');
  await once(primary, 'listening');
  cleanup.push(() => { primary.close(); primary.closeAllConnections(); });
  env.OPENAI_BASE_URL = 'http://127.0.0.1:' + primary.address().port + '/v1';
  writeFileSync(join(home, 'config.toml'), [
    'model_provider = "fixture"', 'check_for_update_on_startup = false',
    '[model_providers.fixture]', 'name = "Fixture"', 'wire_api = "responses"',
    'base_url = "' + env.OPENAI_BASE_URL + '"', 'requires_openai_auth = false',
    'supports_websockets = false', '',
  ].join('\n'));
  const calls = { A: [], B: [] };
  const collaborators = {};
  let first;
  for (const alias of ['A', 'B']) {
    const server = http.createServer(async (req, res) => {
      let raw = '';
      for await (const chunk of req) raw += chunk;
      calls[alias].push({ body: JSON.parse(raw), headers: req.headers });
      // The first job cannot complete unless the second request is in flight.
      if (alias === 'A') {
        first = res;
      } else if (calls.B.length === 1) {
        res.writeHead(503).end('fake-key-B');
      } else {
        res.end(JSON.stringify({ content: [{ type: 'text', text: '审稿完成' }] }));
      }
      if (first && calls.B.length === 1) {
        first.end(JSON.stringify({ choices: [{ message: { content: '草稿完成' } }] }));
        first = null;
      }
    });
    server.listen(0, '127.0.0.1');
    await once(server, 'listening');
    cleanup.push(() => { server.close(); server.closeAllConnections(); });
    collaborators[alias] = {
      provider: alias, role: alias, model: 'shared-name', timeoutMs: 5000,
      endpoint: 'http://127.0.0.1:' + server.address().port + '/test',
      protocol: alias === 'A' ? 'openai' : 'anthropic',
      apiKeyEnv: alias === 'A' ? 'ORCHESTER_SLOT1_KEY' : 'ORCHESTER_SLOT2_KEY',
    };
  }
  writeFileSync(env.ORCHESTER_CONFIG, JSON.stringify({ collaborators }));
  const call = await host(t, env, cleanup);
  const original = await call('model_picker');
  assert.equal(original.selected, null);
  const firstModel = original.models[0];
  assert.ok(firstModel.available && firstModel.source === 'standalone');
  writeFileSync(env.ORCHESTER_CONFIG, JSON.stringify({ collaborators: { B: collaborators.B } }));
  assert.deepEqual((await call('refresh_model_picker')).models.map(m => m.alias), ['B']);
  writeFileSync(env.ORCHESTER_CONFIG, JSON.stringify({ collaborators }));
  assert.equal((await call('refresh_model_picker')).models.length, 2);
  const choice = { source: 'standalone', alias: 'A', model_id: firstModel.model };
  assert.deepEqual(await call('set_collaborator', { model: firstModel.model }), { selected: true, ...choice });
  const saved = join(home, '.orchester', 'collaborator.json');
  assert.deepEqual(JSON.parse(readFileSync(saved)), { version: 1, ...choice });
  const inventory = await call('list_collaborators');
  assert.deepEqual(inventory.selected, choice);
  assert.deepEqual(inventory.collaborators.map(c => c.alias), ['A', 'B']);
  assert.equal(calls.A.length + calls.B.length, 0, 'selection must not start a model turn');
  const start = alias => call('delegate', {
    ...(alias === 'A' ? {} : { alias }), task: '只读', material: '选段' + alias, inputVersion: 'v1',
  });
  async function result({ jobId }) {
    for (let i = 0; i < 120; i++) {
      if ((await call('get_progress', { jobId })).status !== 'running') return call('get_result', { jobId });
      await delay(50);
    }
    assert.fail('job still running');
  }
  const a = await start('A');
  const b = await start('B');
  const draft = await result(a);
  assert.equal(draft.output, '草稿完成');
  assert.equal((await result(b)).error, 'provider_http_503');
  assert.equal((await result(await start('B'))).output, '审稿完成');
  assert.deepEqual(await result(a), draft);
  assert.deepEqual(await call('clear_collaborator'), { cleared: true });
  assert.equal((await call('model_picker')).selected, null);
  assert.equal(primaryTurns, 0, 'the primary Codex provider must not receive a turn');
  assert.equal(calls.A.length, 1);
  assert.equal(calls.B.length, 2);
  for (const [alias, requests] of Object.entries(calls)) {
    for (const { body, headers } of requests) {
      assert.equal(headers.authorization, alias === 'A' ? 'Bearer fake-key-A' : undefined);
      assert.equal(headers['x-api-key'], alias === 'B' ? 'fake-key-B' : undefined);
      assert.deepEqual(JSON.parse(body.messages[0].content), { task: '只读', material: '选段' + alias });
    }
  }
});
