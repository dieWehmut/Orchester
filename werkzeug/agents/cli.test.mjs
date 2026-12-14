import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const CLI = fileURLToPath(new URL('./fleet.mjs', import.meta.url));
const SESSION = '01900000-0000-7000-8000-000000000001';
const FAKE_CODEX = `const fs = require('node:fs');
const SESSION = ${JSON.stringify(SESSION)};
const args = process.argv.slice(2);
const input = fs.readFileSync(0, 'utf8');
const log = value => fs.appendFileSync(process.env.FAKE_CODEX_LOG, JSON.stringify(value) + '\\n');
log({ args, input });
process.on('SIGINT', () => { log({ signal: 'SIGINT' }); process.exit(130); });
const emit = value => process.stdout.write(JSON.stringify(value) + '\\n');
const hold = input.includes('HOLD');
if (hold) setTimeout(() => {}, 8000);
emit({ type: 'thread.started', thread_id: SESSION });
if (!hold) {
  const text = input.includes('FOLLOW_UP') ? 'follow up reply' : 'first reply';
  emit({ type: 'item.completed', item: { type: 'agent_message', text } });
  emit({ type: 'turn.completed', usage: { input_tokens: 1, output_tokens: 1 } });
}
`;

function setup(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'orchester-cli-test-'));
  t.after(async () => { await delay(150); fs.rmSync(root, { recursive: true, force: true }); });
  const bin = path.join(root, 'bin');
  const work = path.join(root, 'work');
  const state = path.join(root, 'state');
  const codexHome = path.join(root, 'codex-home');
  const home = path.join(root, 'home');
  for (const dir of [bin, work, state, codexHome, home]) fs.mkdirSync(dir, { mode: 0o700 });
  const calls = path.join(root, 'calls.jsonl');
  const script = path.join(bin, 'fake-codex.cjs');
  fs.writeFileSync(script, FAKE_CODEX, { mode: 0o600 });
  const wrapper = `#!/bin/sh\nexec ${JSON.stringify(process.execPath)} ${JSON.stringify(script)} "$@"\n`;
  fs.writeFileSync(path.join(bin, 'codex'), wrapper, { mode: 0o755 });
  const env = {
    PATH: [bin, path.dirname(process.execPath), '/usr/bin', '/bin'].join(':'),
    HOME: home,
    XDG_STATE_HOME: state,
    CODEX_HOME: codexHome,
    FAKE_CODEX_LOG: calls,
  };
  const run = (args, input) => {
    const result = spawnSync(process.execPath, [CLI, ...args], {
      cwd: work,
      env,
      input,
      encoding: 'utf8',
      timeout: 15000,
    });
    assert.ifError(result.error);
    return result;
  };
  const tasks = items => {
    const file = path.join(root, 'tasks.json');
    fs.writeFileSync(file, JSON.stringify(items.map(item => ({ cwd: work, ...item }))));
    return file;
  };
  const callLog = () => (fs.existsSync(calls)
    ? fs.readFileSync(calls, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse)
    : []);
  return { state, run, tasks, callLog };
}

const parse = output => output.trim().split('\n').filter(Boolean).map(line => JSON.parse(line));
const ok = (run, args) => {
  const result = run(args);
  assert.equal(result.status, 0, result.stderr || result.stdout);
  return result.stdout;
};

test('start -> wait -> messages -> send resumes thread', async t => {
  const { state, run, tasks, callLog } = setup(t);
  const started = run(['start', tasks([{ name: 'alpha', prompt: 'first' }]), '--jobs', '1']);
  assert.equal(started.status, 0, started.stderr);
  const { run: id, total } = parse(started.stdout).at(-1);
  assert.equal(total, 1);
  assert.match(id, /^\d{13}-[a-f0-9]{8}$/);
  assert.ok(fs.existsSync(path.join(state, 'orchester-fleet', id)));

  const waited = run(['wait', id, '--timeout', '10']);
  assert.equal(waited.status, 0, waited.stderr);
  const done = parse(waited.stdout).at(-1);
  assert.equal(done.agents[0].status, 'completed');
  assert.equal(done.agents[0].session, SESSION);
  assert.equal(done.agents[0].turn, 1);

  const events = parse(ok(run, ['messages', id, 'alpha']));
  assert.deepEqual(events.filter(e => e.event === 'message').map(e => e.text), ['first reply']);
  for (const event of ['started', 'thread.started', 'turn.completed', 'completed']) {
    assert.ok(events.some(e => e.event === event), event);
  }

  assert.deepEqual(
    parse(ok(run, ['send', id, 'alpha', 'FOLLOW_UP'])).at(-1),
    { run: id, action: 'send', name: 'alpha' },
  );
  const resumed = run(['wait', id, '--timeout', '10']);
  assert.equal(resumed.status, 0, resumed.stderr);
  assert.equal(parse(resumed.stdout).at(-1).agents[0].turn, 2);

  const after = parse(ok(run, ['messages', id, 'alpha']));
  assert.deepEqual(
    after.filter(e => e.event === 'message').map(e => e.text),
    ['first reply', 'follow up reply'],
  );
  assert.ok(after.some(e => e.event === 'enqueued'));

  const calls = callLog();
  assert.equal(calls.length, 2);
  assert.equal(calls[0].args.includes('resume'), false);
  const resume = calls[1].args.indexOf('resume');
  assert.ok(resume >= 0);
  assert.equal(calls[1].args[resume + 1], SESSION);
  assert.match(calls[1].input, /FOLLOW_UP/);
});

test('interrupt stops running agent and records cancellation', async t => {
  const { run, tasks, callLog } = setup(t);
  const started = run(['start', tasks([{ name: 'hold', prompt: 'HOLD' }]), '--jobs', '1']);
  assert.equal(started.status, 0, started.stderr);
  const { run: id } = parse(started.stdout).at(-1);

  let events = [];
  const deadline = Date.now() + 6000;
  while (Date.now() < deadline) {
    const current = run(['messages', id, 'hold']);
    if (current.status === 0) events = parse(current.stdout);
    if (events.some(e => e.event === 'thread.started')) break;
    await delay(50);
  }
  assert.ok(events.some(e => e.event === 'thread.started'), 'fake codex did not start');

  assert.deepEqual(
    parse(ok(run, ['interrupt', id, 'hold'])).at(-1),
    { run: id, action: 'interrupt', name: 'hold' },
  );
  const waited = run(['wait', id, '--timeout', '10']);
  assert.equal(waited.status, 1, waited.stderr || waited.stdout);
  const view = parse(waited.stdout).at(-1);
  assert.equal(view.agents[0].status, 'cancelled');
  assert.equal(view.agents[0].pending, 0);

  const messages = parse(ok(run, ['messages', id, 'hold']));
  assert.ok(messages.some(e => e.event === 'stopping'));
  assert.ok(messages.some(e => e.event === 'cancelled'));
  assert.ok(callLog().some(entry => entry.signal === 'SIGINT'));
});
