import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { loadCollaborators } from '../config.mjs';
import { isPublic } from '../network.mjs';

const example = join(import.meta.dirname, '..', 'providers.example.json');

test('example aliases expose destinations and limits without key names or paths', () => {
  const collaborators = loadCollaborators(example);
  assert.deepEqual([...collaborators.keys()], ['author', 'analyst', 'reviewer']);
  for (const { info, endpoint } of collaborators.values()) {
    assert.equal(info.simulated, false);
    assert.equal(info.destination, new URL(endpoint).origin);
    assert.equal(info.maxTokens, 2048);
    assert.doesNotMatch(JSON.stringify(info), /ORCHESTER|endpoint/);
  }
});

test('bad explicit configuration fails closed', t => {
  const dir = mkdtempSync(join(tmpdir(), 'orchester-'));
  t.after(() => rmSync(dir, { recursive: true }));
  const path = join(dir, 'providers.json');
  assert.throws(() => loadCollaborators(path), /invalid_config/);
  assert.throws(() => loadCollaborators('providers.json'), /invalid_config/);
  const valid = {
    role: 'A', provider: 'A', model: 'A', protocol: 'openai',
    apiKeyEnv: 'ORCHESTER_A_KEY', endpoint: 'https://a.example/v1/chat/completions',
  };
  function load(changes, extra = {}) {
    const collaborators = { a: { ...valid, ...changes }, ...extra };
    writeFileSync(path, '\uFEFF' + JSON.stringify({ collaborators }));
    return loadCollaborators(path);
  }
  for (const endpoint of [
    'file:///config', 'http://a.example', 'https://a.example/#key', 'https://a.example/?x=1',
    'https://user:password@a.example', 'https://localhost', 'https://host.local',
    'https://10.1.1.1', 'https://[::ffff:127.0.0.1]', 'http://127.1:9090',
    'http://2130706433:80', 'http://localhost:8080', 'http://127.0.0.1', 'http://[::1]:0',
  ]) assert.throws(() => load({ endpoint }), /invalid_config/, endpoint);
  for (const changes of [
    { apiKey: 'forbidden' }, { apiKeyEnv: 'OPENAI_API_KEY' }, { apiKeyEnv: 'PATH' },
    { protocol: 'mock' }, { maxTokens: 99999 }, { timeoutMs: -1 }, { model: {} },
  ]) assert.throws(() => load(changes), /invalid_config/);
  assert.throws(() => load({}, { b: { ...valid, endpoint: 'https://b.example' } }), /invalid_config/);
  assert.ok(load({ endpoint: 'http://[::1]:8080/v1/messages' }).has('a'));
});

test('containsKey and readKey handle short, empty and invalid key values consistently', () => {
  const providers = new URL('../providers.mjs', import.meta.url).href;
  const code = "import { containsKey, describeCollaborator } from " + JSON.stringify(providers) + ";" +
    "const info = { alias: 'a', simulated: false };" +
    "const configured = name => describeCollaborator({ info, apiKeyEnv: name }).keyConfigured;" +
    "console.log(JSON.stringify({" +
    "  one: configured('ORCHESTER_ONE_KEY')," +
    "  short: configured('ORCHESTER_SHORT_KEY')," +
    "  long: configured('ORCHESTER_LONG_KEY')," +
    "  blank: configured('ORCHESTER_BLANK_KEY')," +
    "  missing: configured('ORCHESTER_MISSING_KEY')," +
    "  invalid: configured('ORCHESTER_INVALID_KEY')," +
    "  oneMatch: containsKey('a~b')," +
    "  shortEmbedded: containsKey('prefix z9Q7k suffix')," +
    "  longEmbedded: containsKey('prefix long-secret suffix')," +
    "  invalidEmbedded: containsKey('prefix two words suffix')," +
    "  emptyKey: containsKey('plain text')," +
    "  blankValue: containsKey('')," +
    "}));";
  const env = {
    ORCHESTER_ONE_KEY: '~', ORCHESTER_SHORT_KEY: 'z9Q7k', ORCHESTER_LONG_KEY: 'long-secret',
    ORCHESTER_BLANK_KEY: '', ORCHESTER_INVALID_KEY: 'two words',
  };
  if (process.env.SystemRoot) env.SystemRoot = process.env.SystemRoot;
  const raw = execFileSync(process.execPath, ['--input-type=module', '-e', code], { encoding: 'utf8', env });
  assert.deepEqual(JSON.parse(raw), {
    one: true, short: true, long: true, blank: false, missing: false, invalid: false,
    oneMatch: true, shortEmbedded: true, longEmbedded: true, invalidEmbedded: true,
    emptyKey: false, blankValue: false,
  });
});

test('public DNS answers exclude private, special-use and mapped addresses', () => {
  for (const address of [
    '0.0.0.0', '10.1.0.1', '100.100.100.200', '127.0.0.1', '169.254.169.254',
    '172.16.1.1', '192.168.1.1', '198.18.0.1', '224.0.0.1', '255.255.255.255',
    '::1', '::ffff:127.0.0.1', 'fe80::1', 'fd00::1', '64:ff9b::1', '2002::1', '2001:db8::1',
  ]) assert.equal(isPublic(address), false, address);
  for (const address of ['1.1.1.1', '2606:4700:4700::1111']) assert.equal(isPublic(address), true);
});
