// The desktop and the plugin share only this small user preference. Never
// persist a prompt, endpoint, config path, credential or temporary job state.
import { randomUUID } from 'node:crypto';
import { lstatSync, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { ProviderError } from './network.mjs';

const aliasPattern = /^[a-zA-Z0-9][\w.-]{0,63}$/;
export const modelPattern = /^(?:orchester-[a-zA-Z0-9][\w.-]{0,63}-[0-9a-f]{16}|[0-9a-f]{64})$/;

export function matches(choice, item) {
  return Boolean(choice && item && !item.info.simulated &&
    choice.source === (item.run ? 'desktop' : 'standalone') &&
    choice.model_id === item.modelId && choice.alias === item.info.alias);
}

function valid(value) {
  if (!value || value.version !== 1 || Object.keys(value).length !== 4 ||
      typeof value.alias !== 'string' || !aliasPattern.test(value.alias) ||
      typeof value.model_id !== 'string' || !modelPattern.test(value.model_id)) return false;
  return value.source === 'desktop'
    ? value.model_id.slice(0, -16) === 'orchester-' + value.alias + '-'
    : value.source === 'standalone' && /^[0-9a-f]{64}$/.test(value.model_id);
}

export function preferencesAt(home = homedir()) {
  const dir = join(home, '.orchester');
  const path = join(dir, 'collaborator.json');
  function checkPath() {
    if (!isAbsolute(home) || /^[\\/]{2}/.test(home)) throw new ProviderError('invalid_config');
    const directory = lstatSync(dir, { throwIfNoEntry: false });
    if (directory && !directory.isDirectory()) throw new ProviderError('invalid_config');
    const file = lstatSync(path, { throwIfNoEntry: false });
    if (file && !file.isFile()) throw new ProviderError('invalid_config');
    return file;
  }

  function read() {
    const file = checkPath();
    if (!file) return null;
    if (file.size <= 2048) {
      const raw = readFileSync(path, 'utf8').replace(/^\uFEFF/, '');
      try {
        const value = JSON.parse(raw);
        if (valid(value)) return value;
      } catch { /* Treat a corrupt or incompatible choice as stale. */ }
    }
    return { stale: true };
  }

  function write(choice) {
    const value = { version: 1, source: choice.source, alias: choice.alias, model_id: choice.model_id };
    if (!valid(value) || value.source !== 'standalone') throw new ProviderError('invalid_config');
    checkPath();
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    const temp = join(dir, '.collaborator-' + randomUUID() + '.tmp');
    writeFileSync(temp, JSON.stringify(value) + '\n', { flag: 'wx', mode: 0o600 });
    try {
      renameSync(temp, path);
    } catch (error) {
      try { unlinkSync(temp); } catch { /* best effort */ }
      throw error;
    }
  }

  function clear() {
    if (checkPath()) unlinkSync(path);
  }

  return { read, write, clear };
}
