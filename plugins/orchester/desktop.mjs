// Only the desktop runtime can resolve credentials for models shared by the app.
import { execFile } from 'node:child_process';
import { statSync } from 'node:fs';
import { homedir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { ProviderError } from './network.mjs';

const errorCode = /^(?:stale_selection|access_denied|desktop_unavailable|missing_or_invalid_key|invalid_config|invalid_arguments|network_error|provider_http_\d{3}|invalid_response|output_too_large|response_too_large)$/;

function workerPath() {
  const local = process.env.LOCALAPPDATA || join(homedir(), 'AppData', 'Local');
  if (!isAbsolute(local) || /^[\\/]{2}/.test(local)) throw new ProviderError('desktop_unavailable');
  return { local, exe: join(local, 'Orchester', 'orchester-desktop.exe') };
}

export function runDesktopWorker(payload, signal) {
  const { local, exe } = workerPath();
  const { SystemRoot, USERPROFILE, TEMP, TMP, APPDATA } = process.env;
  return new Promise((resolve, reject) => {
    const fail = err => reject(new ProviderError(
      ['EACCES', 'EPERM'].includes(err?.code) ? 'access_denied' : 'desktop_unavailable'));
    const child = execFile(exe, ['--chatgpt-worker'], {
      windowsHide: true, shell: false, signal, cwd: local, maxBuffer: 256 * 1024,
      env: { SystemRoot, USERPROFILE, TEMP, TMP, APPDATA, LOCALAPPDATA: local },
      timeout: payload.timeoutMs ?? 8000,
    }, (err, stdout) => {
      if (err) return fail(err);
      try {
        const data = JSON.parse(stdout);
        if (data.error) {
          if (typeof data.error !== 'string' || !errorCode.test(data.error)) return fail();
          return reject(new ProviderError(data.error));
        }
        resolve(data);
      } catch { fail(); }
    });
    child.stdin.on('error', fail);
    child.stdin.end(JSON.stringify(payload));
  });
}

function present(path) {
  try {
    if (statSync(path).isFile()) return true;
  } catch (err) {
    if (err.code === 'ENOENT') return false;
    if (['EACCES', 'EPERM'].includes(err.code)) throw new ProviderError('access_denied');
  }
  throw new ProviderError('desktop_unavailable');
}

export function hasDesktopGrants() {
  return process.platform === 'win32' && present(join(homedir(), '.orchester', 'chatgpt-models.json'));
}

export function desktopInstalled() {
  return process.platform === 'win32' && present(workerPath().exe);
}

export async function readDesktop(invoke = runDesktopWorker) {
  const { collaborators, unavailable } = await invoke({ op: 'list' });
  if (!Array.isArray(collaborators) || collaborators.length > 32) throw new ProviderError('invalid_config');
  const entries = collaborators.map(entry => {
    if (!entry || typeof entry !== 'object') throw new ProviderError('invalid_config');
    const { id, alias, role, protocol, provider, model, destination, maxTokens, timeoutMs, keyConfigured } = entry;
    if (typeof id !== 'string' || !/^[0-9a-f]{64}$/.test(id) ||
        typeof alias !== 'string' || !/^[a-zA-Z0-9][\w.-]{0,63}$/.test(alias) ||
        !['responses', 'anthropic'].includes(protocol) ||
        !Number.isInteger(timeoutMs) || timeoutMs < 100 || timeoutMs > 120000 ||
        !Number.isInteger(maxTokens) || maxTokens < 1 || maxTokens > 8192 ||
        ![role, provider, model, destination].every(v =>
          typeof v === 'string' && v.trim() && v.length <= 512 && !/\p{Cc}/u.test(v))) {
      throw new ProviderError('invalid_config');
    }
    if (!/^https?:\/\//.test(destination) || !URL.canParse(destination) ||
        new URL(destination).origin !== destination) throw new ProviderError('invalid_config');
    const modelId = 'orchester-' + alias + '-' + id.slice(0, 16);
    if (entry.model_id !== undefined && entry.model_id !== modelId) throw new ProviderError('invalid_config');
    return {
      modelId,
      info: { source: 'orchester', simulated: false, alias, role, model, protocol, destination, provider,
        maxTokens, timeoutMs, keyConfigured: keyConfigured === true },
      async run({ task, material }, signal) {
        // The worker repeats the grant check, even if the app revoked it after this listing.
        const reply = await invoke({ op: 'delegate', id, alias, role, maxTokens, timeoutMs, task, material }, signal);
        if (!reply?.output || typeof reply.output !== 'string' || reply.output.length > 16384) {
          throw new ProviderError('invalid_response');
        }
        const count = value => Number.isSafeInteger(value) && value >= 0 ? value : null;
        const inputTokens = count(reply.usage?.inputTokens), outputTokens = count(reply.usage?.outputTokens);
        const source = inputTokens === null && outputTokens === null ? 'unavailable' : 'provider';
        return { output: reply.output, truncated: reply.truncated === true,
          usage: { source, inputTokens, outputTokens } };
      },
    };
  });
  return { entries, unavailable: Number.isSafeInteger(unavailable) ? unavailable : 0 };
}
