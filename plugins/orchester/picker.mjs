import { runDesktopWorker } from './desktop.mjs';
import { ProviderError } from './network.mjs';

const providers = ['orchester', 'openai'];
const slug = /^[a-zA-Z0-9][\w.-]{0,127}$/;
const uuid = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
const errors = ['desktop_unavailable', 'codex_unavailable', 'stale_selection', 'invalid_arguments'];
const empty = { type: 'object', properties: {}, additionalProperties: false };
const readOnly = { readOnlyHint: true, openWorldHint: false };
const appOnly = { ui: { visibility: ['app'] } };

export const pickerResource = {
  uri: 'ui://orchester/model-picker-v0.3.0.html',
  name: '选择模型',
  mimeType: 'text/html;profile=mcp-app',
};

export const pickerTools = [
  {
    name: 'model_picker', title: '选择模型',
    description: 'List Orchester and official GPT models for a new ChatGPT chat. Display the picker or show the list as text. Never opens or changes a chat.',
    inputSchema: empty, annotations: readOnly,
    _meta: { ui: { resourceUri: pickerResource.uri } },
  },
  {
    name: 'refresh_model_picker',
    description: 'Picker UI only. Read the latest desktop model list without rendering a new picker.',
    inputSchema: empty, annotations: readOnly, _meta: appOnly,
  },
  {
    name: 'open_model_chat', title: '在 ChatGPT 中新建',
    description: 'Picker UI only. Open a new empty ChatGPT chat after the user clicks the create button and approves. Never send a prompt or retry.',
    inputSchema: {
      type: 'object', required: ['provider', 'model'], additionalProperties: false,
      properties: {
        provider: { type: 'string', enum: providers },
        model: { type: 'string', pattern: slug.source, description: 'Exact model slug from the picker.' },
      },
    },
    annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: true },
    _meta: appOnly,
  },
];

function validModel({ provider, model }) {
  return providers.includes(provider) && typeof model === 'string' && slug.test(model);
}

function displayText(value) {
  return typeof value === 'string' && value.length <= 256 && !/\p{Cc}/u.test(value);
}

// Only the display fields cross the bridge, even if a newer worker adds private metadata.
function catalog({ models }) {
  if (!Array.isArray(models)) return { error: 'desktop_unavailable' };
  const entries = [];
  for (const item of models) {
    if (!item || !validModel(item) || !displayText(item.label) || !item.label.trim() ||
        !displayText(item.detail) || typeof item.available !== 'boolean') {
      return { error: 'desktop_unavailable' };
    }
    const { provider, model, label, detail, available } = item;
    entries.push({ provider, model, label, detail, available });
  }
  return { models: entries.sort((a, b) => providers.indexOf(a.provider) - providers.indexOf(b.provider)) };
}

export async function callPicker(name, args, invoke = runDesktopWorker) {
  const invalid = { error: 'invalid_arguments' };
  if (!args || typeof args !== 'object' || Array.isArray(args)) return invalid;
  try {
    if (name === 'model_picker' || name === 'refresh_model_picker') {
      if (Object.keys(args).length) return invalid;
      return catalog(await invoke({ op: 'picker' }));
    }
    if (name !== 'open_model_chat' || Object.keys(args).length !== 2 || !validModel(args)) return invalid;
    const { provider, model } = args;
    const { threadId, opened } = await invoke({ op: 'open_chat', provider, model });
    if (opened !== true || typeof threadId !== 'string' || !uuid.test(threadId)) {
      return { error: 'desktop_unavailable' };
    }
    return { threadId, opened };
  } catch (err) {
    return { error: err instanceof ProviderError && errors.includes(err.message) ? err.message : 'desktop_unavailable' };
  }
}
