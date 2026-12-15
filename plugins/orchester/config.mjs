import { createHash } from 'node:crypto';
import { readFileSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { isIP } from 'node:net';

const demo = [
  { alias: 'mock-author', role: '作者', provider: 'Mock A', model: 'mock-author-v1' },
  { alias: 'mock-reviewer', role: '审稿', provider: 'Mock B', model: 'mock-reviewer-v1' },
];

function check(ok) {
  if (!ok) throw new Error('invalid_config');
}

function record(value, fields) {
  check(value && typeof value === 'object' && !Array.isArray(value));
  if (fields) check(Object.keys(value).every(key => fields.includes(key)));
}

function destination(endpoint) {
  check(typeof endpoint === 'string' && endpoint.length <= 512);
  // Validate the literal host too. URL parsing normalizes e.g. 127.1 to 127.0.0.1.
  const match = /^https?:\/\/([A-Za-z0-9.-]+|\[::1\])(?::(\d+))?(\/[\w./~-]*)?$/.exec(endpoint);
  check(match && match[2] !== '0');
  const url = new URL(endpoint);
  if (['127.0.0.1', '[::1]'].includes(match[1])) {
    check(url.protocol === 'http:' && Number(match[2]) > 0);
  } else {
    check(url.protocol === 'https:' && !isIP(url.hostname));
    check(/^([a-z0-9-]+\.)+[a-z][a-z0-9-]*$/.test(url.hostname));
    check(!/\.(localhost|local|internal|lan|home)$/.test(url.hostname));
  }
  return url.origin;
}

function parseConfig(config) {
  record(config, ['collaborators']);
  record(config.collaborators);
  const entries = Object.entries(config.collaborators);
  check(entries.length > 0 && entries.length <= 32);
  const origins = new Map();
  return new Map(entries.map(([alias, entry]) => {
    check(/^[a-zA-Z0-9][\w.-]{0,63}$/.test(alias));
    record(entry, ['role', 'provider', 'model', 'protocol', 'endpoint', 'apiKeyEnv', 'maxTokens', 'timeoutMs']);
    const { role, provider, model, protocol, endpoint, apiKeyEnv, maxTokens = 2048, timeoutMs = 60000 } = entry;
    for (const label of [role, provider, model]) {
      check(typeof label === 'string' && label.trim() && label.length <= 128 && !/\p{Cc}/u.test(label));
    }
    check(['openai', 'anthropic', 'responses'].includes(protocol));
    check(Number.isInteger(maxTokens) && maxTokens >= 1 && maxTokens <= 8192);
    check(Number.isInteger(timeoutMs) && timeoutMs >= 100 && timeoutMs <= 120000);
    check(typeof apiKeyEnv === 'string' && /^ORCHESTER_[A-Z0-9_]{1,64}_KEY$/.test(apiKeyEnv));
    const origin = destination(endpoint);
    check(!origins.has(apiKeyEnv) || origins.get(apiKeyEnv) === origin);
    origins.set(apiKeyEnv, origin);
    // A changed endpoint (including its path) is a new destination even if
    // the visible alias is reused. Neither the key nor its value is persisted.
    const identity = [alias, provider, protocol, model, endpoint, role, maxTokens, timeoutMs];
    const modelId = createHash('sha256').update(JSON.stringify(identity)).digest('hex');
    const info = { alias, role, provider, model, protocol, simulated: false, source: 'standalone',
      destination: origin, maxTokens, timeoutMs };
    return [alias, { info, endpoint, apiKeyEnv, modelId }];
  }));
}

export function loadCollaborators(path = process.env.ORCHESTER_CONFIG, home = homedir()) {
  const file = path ?? join(home, '.orchester', 'providers.json');
  check(isAbsolute(file) && !/^[\\/]{2}/.test(file));
  try {
    const stat = statSync(file);
    check(stat.isFile() && stat.size <= 65536);
    return parseConfig(JSON.parse(readFileSync(file, 'utf8').replace(/^\uFEFF/, '')));
  } catch (error) {
    if (path !== undefined || error.code !== 'ENOENT') throw new Error('invalid_config');
    return new Map(demo.map(item => [item.alias, {
      info: { ...item, protocol: 'mock', simulated: true, destination: 'local', timeoutMs: 5000 },
    }]));
  }
}
