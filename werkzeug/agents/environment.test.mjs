import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

import { prepare } from './environment.mjs';

function lstatIfPresent(file) {
  return fs.lstatSync(file, { throwIfNoEntry: false });
}

function createFixture(t, config) {
  const previousCodexHome = process.env.CODEX_HOME;
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'orchester-environment-test-'));
  const home = path.join(root, 'home');
  fs.mkdirSync(home, { recursive: true });
  if (config !== undefined) {
    fs.writeFileSync(path.join(home, 'config.toml'), config);
  }
  process.env.CODEX_HOME = home;
  t.after(() => {
    if (previousCodexHome === undefined) delete process.env.CODEX_HOME;
    else process.env.CODEX_HOME = previousCodexHome;
    fs.rmSync(root, { recursive: true, force: true });
  });
  return { home, run: path.join(root, 'run') };
}

function closeOnTeardown(t, prepared) {
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    prepared.close();
  };
  t.after(() => {
    try {
      close();
    } catch {
      // Keep teardown from masking the assertion that failed.
    }
  });
  return close;
}

test('deduplicates bearer tokens per provider without mixing providers', (t) => {
  const source = [
    'model = "gpt-5"',
    '',
    '[model_providers.alpha]',
    'name = "Alpha"',
    'experimental_bearer_token = "fixture-alpha-first"',
    'experimental_bearer_token = "fixture-alpha-duplicate"',
    'base_url = "https://alpha.invalid/v1"',
    '',
    '[model_providers.beta]',
    'name = "Beta"',
    "experimental_bearer_token = 'fixture-beta-first'",
    'experimental_bearer_token = "fixture-beta-duplicate"',
    'base_url = "https://beta.invalid/v1"',
    '',
    '[profiles.safe]',
    'experimental_bearer_token = "fixture-profile-untouched"',
  ].join('\n');
  const expected = [
    'model = "gpt-5"',
    '',
    '[model_providers.alpha]',
    'name = "Alpha"',
    'experimental_bearer_token = "fixture-alpha-first"',
    'base_url = "https://alpha.invalid/v1"',
    '',
    '[model_providers.beta]',
    'name = "Beta"',
    "experimental_bearer_token = 'fixture-beta-first'",
    'base_url = "https://beta.invalid/v1"',
    '',
    '[profiles.safe]',
    'experimental_bearer_token = "fixture-profile-untouched"',
  ].join('\n');
  const fixture = createFixture(t, source);

  const prepared = prepare(fixture.run, false);
  closeOnTeardown(t, prepared);

  const isolatedHome = path.join(fixture.run, 'cli');
  assert.equal(prepared.env.CODEX_HOME, isolatedHome);
  assert.deepEqual(prepared.args, []);
  assert.equal(fs.readFileSync(path.join(fixture.home, 'config.toml'), 'utf8'), source);
  assert.equal(fs.readFileSync(path.join(isolatedHome, 'config.toml'), 'utf8'), expected);
});

test('keeps the first duplicate literal for a legacy provider without editing its source', (t) => {
  const source = [
    'model = "gpt-5"',
    '',
    '[model_providers.legacy-wsl]',
    'experimental_bearer_token = "fixture-legacy-token"',
    'experimental_bearer_token = "fixture-legacy-token"',
    'experimental_bearer_token = "fixture-legacy-token"',
    'request_max_retries = 3',
  ].join('\n');
  const expected = [
    'model = "gpt-5"',
    '',
    '[model_providers.legacy-wsl]',
    'experimental_bearer_token = "fixture-legacy-token"',
    'request_max_retries = 3',
  ].join('\n');
  const fixture = createFixture(t, source);

  const prepared = prepare(fixture.run, false);
  closeOnTeardown(t, prepared);

  const sourcePath = path.join(fixture.home, 'config.toml');
  const cleanedPath = path.join(prepared.env.CODEX_HOME, 'config.toml');
  assert.notEqual(prepared.env.CODEX_HOME, fixture.home);
  assert.equal(fs.readFileSync(cleanedPath, 'utf8'), expected);
  assert.equal(fs.readFileSync(sourcePath, 'utf8'), source);
});

test('leaves a config without duplicate provider tokens unchanged', (t) => {
  const source = [
    'model = "gpt-5"',
    '',
    '[model_providers.clean]',
    'experimental_bearer_token = "fixture-clean-token"',
  ].join('\n');
  const fixture = createFixture(t, source);

  const prepared = prepare(fixture.run, false);
  closeOnTeardown(t, prepared);

  assert.equal(prepared.env.CODEX_HOME, fixture.home);
  assert.deepEqual(prepared.args, []);
  assert.equal(lstatIfPresent(path.join(fixture.run, 'cli')), undefined);
  assert.equal(fs.readFileSync(path.join(fixture.home, 'config.toml'), 'utf8'), source);
});

test('disables every mcp server only when lean mode is enabled', (t) => {
  const source = [
    'model = "gpt-5"',
    '',
    '[mcp_servers.alpha]',
    'command = "alpha-command"',
    '',
    '[mcp_servers.tools_1]',
    'command = "tools-command"',
    '',
    '[mcp_servers.my-server]',
    'command = "my-server-command"',
    '',
    '[model_providers.alpha]',
    'experimental_bearer_token = "fixture-alpha-token"',
  ].join('\n');
  const fixture = createFixture(t, source);

  const regular = prepare(fixture.run, false);
  closeOnTeardown(t, regular);
  assert.deepEqual(regular.args, []);

  const lean = prepare(fixture.run, true);
  closeOnTeardown(t, lean);
  assert.deepEqual(lean.args, [
    '-c', 'mcp_servers.alpha.enabled=false',
    '-c', 'mcp_servers.tools_1.enabled=false',
    '-c', 'mcp_servers.my-server.enabled=false',
  ]);
  assert.equal(lean.env.CODEX_HOME, fixture.home);
});

test('close removes temporary config resources and isolated links', (t) => {
  const source = [
    '[model_providers.cleanup]',
    'experimental_bearer_token = "fixture-cleanup-first"',
    'experimental_bearer_token = "fixture-cleanup-duplicate"',
  ].join('\n');
  const fixture = createFixture(t, source);
  const agentsPath = path.join(fixture.home, 'AGENTS.md');
  const rulesPath = path.join(fixture.home, 'rules');
  fs.writeFileSync(agentsPath, 'fixture instructions\n');
  fs.mkdirSync(rulesPath);

  const prepared = prepare(fixture.run, false);
  const close = closeOnTeardown(t, prepared);

  const isolatedHome = path.join(prepared.env.CODEX_HOME);
  const configLink = path.join(isolatedHome, 'config.toml');
  const agentsLink = path.join(isolatedHome, 'AGENTS.md');
  const rulesLink = path.join(isolatedHome, 'rules');
  const tempConfig = fs.readlinkSync(configLink);
  const tempDir = path.dirname(tempConfig);

  assert.equal(lstatIfPresent(configLink)?.isSymbolicLink(), true);
  assert.equal(lstatIfPresent(agentsLink)?.isSymbolicLink(), true);
  assert.equal(lstatIfPresent(rulesLink)?.isSymbolicLink(), true);
  assert.equal(fs.readlinkSync(agentsLink), agentsPath);
  assert.equal(fs.readlinkSync(rulesLink), rulesPath);
  assert.equal(fs.existsSync(tempDir), true);

  close();

  assert.equal(lstatIfPresent(configLink), undefined);
  assert.equal(lstatIfPresent(agentsLink), undefined);
  assert.equal(lstatIfPresent(rulesLink), undefined);
  assert.equal(fs.existsSync(tempDir), false);
  assert.equal(fs.readFileSync(path.join(fixture.home, 'config.toml'), 'utf8'), source);
  assert.equal(fs.readFileSync(agentsPath, 'utf8'), 'fixture instructions\n');
  assert.equal(lstatIfPresent(rulesPath)?.isDirectory(), true);
});
