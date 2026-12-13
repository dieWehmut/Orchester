// Register a separate Codex provider. Never change the default or the OpenAI endpoint.
// Usage: node connect-codex.mjs [--remove]   (CODEX_BIN = path to the native codex binary)
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync, unlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

const home = process.env.ORCHESTER_HOME || join(homedir(), '.orchester');
const file = join(home, 'codex-gateway.json');
const remove = process.argv[2] === '--remove';
if (process.argv.length !== (remove ? 3 : 2)) throw Error('Use no arguments to connect, or --remove to disconnect.');
const app = spawn(process.env.CODEX_BIN || 'codex', ['app-server', '--stdio'], {
  windowsHide: true, timeout: 30000, stdio: ['pipe', 'pipe', 'ignore'],
});
const lines = createInterface({ input: app.stdout })[Symbol.asyncIterator]();
let id = 0;
async function call(method, params) {
  app.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: ++id, method, params }) + '\n');
  for (;;) {
    const { value } = await lines.next();
    if (!value) throw Error('Codex exited before completing the operation.');
    const msg = JSON.parse(value);
    if (msg.id !== id || msg.method) continue;
    if (msg.error) throw Error('Codex refused ' + method);
    return msg.result;
  }
}
async function newPairing() {
  const socket = createServer();
  await new Promise((resolve, reject) => socket.once('error', reject).listen(0, '127.0.0.1', resolve));
  const { port } = socket.address();
  await new Promise(resolve => socket.close(resolve));
  return { port, token: randomBytes(32).toString('hex') };
}
try {
  await call('initialize', { clientInfo: { name: 'orchester_setup', version: '0.2.0' }, capabilities: { experimentalApi: true } });
  app.stdin.write('{"jsonrpc":"2.0","method":"initialized"}\n');
  const { data, defaultProviderId } = await call('modelProvider/list', {});
  const existing = data.find(p => p.id === 'orchester');
  const paired = existsSync(file);
  if (existing && !paired) throw Error('An unrelated Orchester provider already exists.');
  if (remove && defaultProviderId === 'orchester') throw Error('Select another default provider before disconnecting.');
  const pair = paired ? JSON.parse(readFileSync(file, 'utf8')) : await newPairing();
  if (!/^[a-f0-9]{64}$/.test(pair.token) || !Number.isInteger(pair.port) || pair.port < 1024 || pair.port > 65535) {
    throw Error('Invalid pairing file. Nothing changed.');
  }
  const base = 'http://localhost:' + pair.port + '/v1';
  if (existing && existing.baseUrl !== base) throw Error('Another application owns the Orchester provider.');
  const provider = {
    name: 'Orchester', base_url: base, wire_api: 'responses', model_catalog_url: base + '/models',
    requires_openai_auth: false, supports_websockets: false, request_max_retries: 0, stream_max_retries: 0,
    http_headers: { 'x-orchester-client': pair.token },
  };
  if (!paired && !remove) {
    mkdirSync(home, { recursive: true, mode: 0o700 });
    writeFileSync(file, JSON.stringify(pair), { flag: 'wx', mode: 0o600 });
  }
  if (remove === Boolean(existing)) {
    await call('config/batchWrite', {
      edits: [{ keyPath: 'model_providers.orchester', mergeStrategy: 'replace', value: remove ? null : provider }],
    });
  }
  if (remove && paired) unlinkSync(file);
  console.log(remove ? 'Disconnected. Restart Orchester and Codex.' :
    'Orchester provider registered. Restart Orchester and Codex. Default provider unchanged.');
} finally {
  app.stdin.end();
  setTimeout(() => app.kill(), 2500).unref();
}
