// Only the desktop runtime can resolve credentials for models shared by the app.
import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { ProviderError } from './network.mjs';

const errorCode = /^(?:stale_selection|codex_unavailable|missing_or_invalid_key|invalid_config|invalid_arguments|network_error|provider_http_\d{3}|invalid_response|output_too_large|response_too_large)$/;

export function runDesktopWorker(payload, signal) {
  const local = process.env.LOCALAPPDATA || join(homedir(), 'AppData', 'Local');
  if (!isAbsolute(local) || /^[\\/]{2}/.test(local)) throw new ProviderError('desktop_unavailable');
  const exe = join(local, 'Orchester', 'orchester-desktop.exe');
  const { SystemRoot, USERPROFILE, TEMP, TMP, APPDATA } = process.env;
  return new Promise((resolve, reject) => {
    const fail = () => reject(new ProviderError('desktop_unavailable'));
    const child = execFile(exe, ['--chatgpt-worker'], {
      windowsHide: true, shell: false, signal, cwd: local, maxBuffer: 256 * 1024,
      env: { SystemRoot, USERPROFILE, TEMP, TMP, APPDATA, LOCALAPPDATA: local },
      timeout: payload.op === 'open_chat' ? 45000 : payload.timeoutMs ?? 8000,
    }, (err, stdout) => {
      if (err) return fail();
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

export function hasDesktopGrants() {
  return process.platform === 'win32' && existsSync(join(homedir(), '.orchester', 'chatgpt-models.json'));
}

export async function readDesktop(invoke = runDesktopWorker) {
  const { collaborators, unavailable } = await invoke({ op: 'list' });
  if (!Array.isArray(collaborators) || collaborators.length > 32) throw new ProviderError('invalid_config');
  const entries = collaborators.map(entry => {
    const { id, alias, role, protocol, provider, model, destination, maxTokens, timeoutMs, keyConfigured } = entry;
    if (!/^[0-9a-f]{64}$/.test(id) || !/^[a-zA-Z0-9][\w.-]{0,63}$/.test(alias) ||
        !['responses', 'anthropic'].includes(protocol) || !Number.isInteger(timeoutMs) ||
        !Number.isInteger(maxTokens) || ![role, provider, model, destination].every(v => typeof v === 'string' && v)) {
      throw new ProviderError('invalid_config');
    }
    return {
      info: { source: 'orchester', simulated: false, alias, role, model, protocol, destination, provider,
        maxTokens, timeoutMs, keyConfigured: keyConfigured === true },
      async run({ task, material }, signal) {
        // The worker repeats the grant check, even if the app revoked it after this listing.
        const reply = await invoke({ op: 'delegate', id, alias, role, maxTokens, timeoutMs, task, material }, signal);
        if (!reply?.output || typeof reply.output !== 'string' || reply.output.length > 16384) {
          throw new ProviderError('invalid_response');
        }
        return { output: reply.output, truncated: reply.truncated === true, usage: reply.usage };
      },
    };
  });
  return { entries, unavailable: Number.isSafeInteger(unavailable) ? unavailable : 0 };
}
