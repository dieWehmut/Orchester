// Exercise a real Codex provider switch using disposable settings and a local model catalog.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

const root = resolve(import.meta.dirname, '../..');
const setup = join(import.meta.dirname, 'connect-codex.mjs');

test('pairing is idempotent and the active provider drives the native Codex model list', async t => {
  const base = join(root, 'tmp');
  mkdirSync(base, { recursive: true });
  const home = mkdtempSync(join(base, 'orchester-provider-'));
  const env = {
    HOME: home, USERPROFILE: home, CODEX_HOME: home, ORCHESTER_HOME: join(home, '.orchester'),
    PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, TEMP: home, TMP: home,
    LOCALAPPDATA: home, APPDATA: home, CODEX_BIN: process.env.CODEX_BIN || 'codex',
    NO_PROXY: 'localhost,127.0.0.1',
  };
  const options = { env, cwd: home, windowsHide: true, timeout: 30000 };
  const settings = join(home, 'config.toml');
  const pairing = join(env.ORCHESTER_HOME, 'codex-gateway.json');
  const connect = (...args) => execFileSync(process.execPath, [setup, ...args], options);
  let child, closed, server;
  t.after(async () => {
    if (child) {
      child.stdin.end();
      const kill = setTimeout(() => child.kill(), 3000);
      await closed;
      clearTimeout(kill);
    }
    server?.closeAllConnections();
    server?.close();
    rmSync(home, { recursive: true, force: true, maxRetries: 3 });
  });
  const baseline = 'model_provider = "openai"\nmodel = "original"\n';
  writeFileSync(settings, baseline);
  connect();
  const initial = readFileSync(settings, 'utf8');
  assert.ok(initial.startsWith(baseline));
  assert.ok(!initial.includes('openai_base_url'));
  connect();
  assert.ok(initial === readFileSync(settings, 'utf8'));
  const pair = JSON.parse(readFileSync(pairing, 'utf8'));
  const model = {
    slug: 'orchester-probe', display_name: 'Probe', description: 'Local catalog fixture',
    visibility: 'list', supported_in_api: true, priority: 1, shell_type: 'shell_command',
    supported_reasoning_levels: [], base_instructions: 'Test only.',
    truncation_policy: { mode: 'tokens', limit: 10000 }, experimental_supported_tools: [],
    support_verbosity: false, input_modalities: ['text'], supports_reasoning_summaries: false,
  };
  server = createServer((req, res) => {
    const valid = req.method === 'GET' && req.url.split('?')[0] === '/v1/models' &&
      req.headers['x-orchester-client'] === pair.token && !req.headers.authorization;
    res.writeHead(valid ? 200 : 403, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ models: valid ? [model] : [] }));
  });
  server.listen(pair.port, '127.0.0.1');
  await once(server, 'listening');
  child = spawn(env.CODEX_BIN, ['-c', 'model_provider="orchester"', 'app-server', '--stdio'],
    { ...options, stdio: ['pipe', 'pipe', 'ignore'] });
  closed = once(child, 'close');
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let id = 0;
  const send = msg => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n');
  async function rpc(method, params = {}) {
    send({ id: ++id, method, params });
    for (;;) {
      const { value } = await lines.next();
      assert.ok(value, 'Codex exited during ' + method);
      const msg = JSON.parse(value);
      if (msg.id !== id || msg.method) continue;
      assert.ok(!msg.error, 'Codex rejected ' + method);
      return msg.result;
    }
  }
  await rpc('initialize', { clientInfo: { name: 'provider_smoke', version: '0.2.0' }, capabilities: { experimentalApi: true } });
  send({ method: 'initialized' });
  const providers = await rpc('modelProvider/list');
  assert.equal(providers.defaultProviderId, 'orchester');
  assert.ok(providers.data.some(p => p.id === 'openai'));
  const { data } = await rpc('model/list');
  assert.deepEqual(data.map(m => m.model), [model.slug]);
  const thread = await rpc('thread/start', { ephemeral: true, cwd: home, model: data[0].model, sandbox: 'read-only' });
  assert.equal(thread.modelProvider, 'orchester');
  assert.equal(thread.model, model.slug);
  child.stdin.end();
  await closed;
  child = null;
  connect('--remove');
  assert.equal(existsSync(pairing), false);
  const remaining = readFileSync(settings, 'utf8');
  assert.ok(remaining.startsWith(baseline) && !remaining.includes('orchester'));
});
