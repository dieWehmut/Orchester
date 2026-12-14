import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

// The user's configured model and reasoning settings are always inherited.
// Handle a duplicate literal in a legacy WSL profile without modifying it.
// No credential is passed on the command line, in the manifest, or in events.
export function prepare(run, lean) {
  const home = process.env.CODEX_HOME || path.join(os.homedir(), '.codex');
  const config = path.join(home, 'config.toml');
  const args = [];
  const env = { ...process.env };
  if (!fs.existsSync(config)) return { env, args, close() {} };
  const original = fs.readFileSync(config, 'utf8');
  const seen = new Set();
  let section = '';
  const rows = original.split('\n').filter(line => {
    const m = line.match(/^\s*\[([^\]]+)\]\s*(?:#.*)?$/);
    if (m) {
      section = m[1];
      const server = section.match(/^mcp_servers\.([a-zA-Z0-9_-]+)$/);
      if (lean && server) args.push('-c', section + '.enabled=false');
    }
    if (!/^model_providers\./.test(section) ||
        !/^\s*experimental_bearer_token\s*=\s*["']/.test(line)) return true;
    if (seen.has(section)) return false;
    seen.add(section);
    return true;
  });
  const content = rows.join('\n');
  if (original === content) return { env, args, close() {} };

  const state = path.join(run, 'cli');
  fs.mkdirSync(state, { recursive:true, mode:0o700 });
  const tmp = fs.mkdtempSync('/dev/shm/orchester-codex-');
  const mapped = new Map();
  function close() {
    for (const [target, source] of mapped) {
      if (fs.lstatSync(target, { throwIfNoEntry:false })?.isSymbolicLink() &&
          fs.readlinkSync(target) === source) fs.unlinkSync(target);
    }
    fs.rmSync(tmp, { recursive:true, force:true });
  }
  function map(file, source) {
    const target = path.join(state, file);
    const old = fs.lstatSync(target, {throwIfNoEntry:false});
    if (old?.isSymbolicLink()) fs.unlinkSync(target);
    else if (old) throw Error('Unexpected file in the isolated CLI home');
    fs.symlinkSync(source, target);
    mapped.set(target, source);
  }
  try {
    const cleaned = path.join(tmp,'config.toml');
    fs.writeFileSync(cleaned, content, {mode:0o600});
    map('config.toml',cleaned);
    for (const name of ['auth.json','AGENTS.md','rules']) {
      const source = path.join(home, name);
      if (fs.existsSync(source)) map(name,source);
    }
    env.CODEX_HOME = state;
    return { env, args, close };
  } catch (error) { close(); throw error; }
}
