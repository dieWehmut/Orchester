import { loadCollaborators } from './config.mjs';
import { desktopInstalled, hasDesktopGrants, readDesktop, runDesktopWorker } from './desktop.mjs';
import { ProviderError } from './network.mjs';
import { matches, preferencesAt } from './preference.mjs';
import { containsKey, describeCollaborator } from './providers.mjs';

const runtime = {
  enabled: hasDesktopGrants, installed: desktopInstalled,
  read: readDesktop, invoke: runDesktopWorker,
};

export function safeError(error) {
  if (error instanceof ProviderError &&
      /^(?:access_denied|desktop_unavailable|duplicate_alias|invalid_config|invalid_arguments|invalid_response|missing_or_invalid_key|selection_required|stale_selection|unknown_alias|list_required)$/.test(error.message)) {
    return { error: error.message };
  }
  if (['EPERM', 'EACCES'].includes(error?.code)) return { error: 'access_denied' };
  return { error: 'invalid_config' };
}

function identity(entry) {
  return { source: entry.run ? 'desktop' : 'standalone', alias: entry.info.alias, model_id: entry.modelId };
}

// Re-read sources and grants on every operation. Prior lists pin the identity
// that was shown for approval. Background picker polls cannot change that pin.
export function createCatalog({ load = loadCollaborators, desktop = runtime, preferences = preferencesAt() } = {}) {
  let listed;
  async function snapshot() {
    const entries = new Map(load());
    let unavailable = 0, desktopUnavailable = false;
    if (desktop.enabled()) {
      for (const [alias, entry] of entries) {
        if (entry.info.simulated) entries.delete(alias);
      }
      // Only a genuinely absent binary can leave old grants behind. Denied
      // local access, malformed replies and worker failures must surface.
      if (!desktop.installed()) {
        desktopUnavailable = true;
      } else {
        const data = await desktop.read();
        unavailable = data.unavailable;
        for (const entry of data.entries) {
          if (entries.has(entry.info.alias)) throw new ProviderError('duplicate_alias');
          entries.set(entry.info.alias, entry);
        }
      }
    }
    for (const item of entries.values()) {
      if ([...Object.values(item.info), item.endpoint].some(value =>
        typeof value === 'string' && containsKey(value))) throw new ProviderError('invalid_config');
    }
    const saved = preferences.read();
    const item = saved && entries.get(saved.alias);
    const selected = matches(saved, item) ? identity(item) : null;
    return { entries, unavailable, desktopUnavailable, selected, staleSelection: Boolean(saved && !selected) };
  }

  function describe(entry) {
    return entry.run ? entry.info : describeCollaborator(entry);
  }

  function pins(entries) {
    return new Map([...entries].map(([name, item]) => [name, JSON.stringify([
      item.modelId, item.info.role, item.info.destination, item.info.maxTokens,
      item.info.timeoutMs, item.apiKeyEnv, item.info.simulated,
    ])]));
  }

  async function list() {
    listed = null;
    const { entries, ...status } = await snapshot();
    listed = { pins: pins(entries), selected: status.selected?.model_id };
    return { collaborators: [...entries.values()].map(describe), ...status };
  }

  async function resolve(alias) {
    const { entries, selected, staleSelection } = await snapshot();
    if (!alias && !selected) throw new ProviderError(staleSelection ? 'stale_selection' : 'selection_required');
    const name = alias ?? selected.alias;
    const item = entries.get(name);
    if (listed === null || (alias && item?.run && !listed)) throw new ProviderError('list_required');
    if (listed && (listed.pins.get(name) !== pins(entries).get(name) ||
        (!alias && listed.selected !== selected.model_id))) throw new ProviderError('stale_selection');
    if (!item) throw new ProviderError('unknown_alias');
    return item;
  }

  async function picker() {
    const { entries, ...status } = await snapshot();
    const models = [];
    for (const entry of entries.values()) {
      const info = describe(entry);
      if (info.simulated) continue;
      models.push({
        model: entry.modelId, alias: info.alias, source: identity(entry).source,
        label: info.model, detail: info.provider + ' · ' + info.role, destination: info.destination,
        available: info.keyConfigured === true,
      });
    }
    return { models, ...status };
  }

  async function select(model) {
    const { entries } = await snapshot();
    const item = [...entries.values()].find(entry => entry.modelId === model && !entry.info.simulated);
    if (!item) throw new ProviderError('stale_selection');
    if (!describe(item).keyConfigured) throw new ProviderError('missing_or_invalid_key');
    const choice = identity(item);
    if (item.run) {
      const receipt = await desktop.invoke({ op: 'set_collaborator', model });
      if (receipt?.selected !== true || !matches(receipt, item)) throw new ProviderError('stale_selection');
    } else {
      preferences.write(choice);
    }
    if (!matches(preferences.read(), item)) throw new ProviderError('stale_selection');
    listed = { pins: pins(entries), selected: choice.model_id };
    return { selected: true, ...choice };
  }

  async function clear() {
    const current = preferences.read();
    if (current?.source === 'desktop' && desktop.installed()) {
      const receipt = await desktop.invoke({ op: 'clear_collaborator' });
      if (receipt?.cleared !== true) throw new ProviderError('invalid_response');
    } else {
      preferences.clear();
    }
    if (preferences.read() !== null) throw new ProviderError('stale_selection');
    if (listed) listed.selected = undefined;
    return { cleared: true };
  }

  return { list, resolve, picker, select, clear };
}
