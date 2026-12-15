import { safeError } from './catalog.mjs';
import { modelPattern } from './preference.mjs';

const empty = { type: 'object', properties: {}, additionalProperties: false };
const readOnly = { readOnlyHint: true, openWorldHint: false };
const localWrite = { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false };

export const pickerResource = {
  uri: 'ui://orchester/model-picker-v0.4.0.html',
  name: '选择协作者',
  mimeType: 'text/html;profile=mcp-app',
};

export const pickerTools = [
  {
    name: 'model_picker', title: '选择协作者',
    description: 'Show available Orchester collaborators and the current local preference. No prompt is sent. The primary Codex model stays unchanged.',
    inputSchema: empty, annotations: readOnly,
    _meta: { ui: { resourceUri: pickerResource.uri } },
  },
  {
    name: 'refresh_model_picker',
    description: 'Picker UI only. Reload standalone collaborators, desktop grants and the current preference.',
    inputSchema: empty, annotations: readOnly, _meta: { ui: { visibility: ['app'] } },
  },
  {
    name: 'set_collaborator', title: '设为默认协作者',
    description: 'Save a user-selected collaborator for future Orchester delegations. Use only on explicit request. Does not delegate, change Codex settings or send any conversation.',
    inputSchema: {
      type: 'object', required: ['model'], additionalProperties: false,
      properties: {
        model: { type: 'string', pattern: modelPattern.source, description: 'Exact opaque model value from model_picker.' },
      },
    },
    annotations: localWrite,
  },
  {
    name: 'clear_collaborator', title: '清除默认协作者',
    description: 'Clear the saved Orchester collaborator on explicit request. Existing jobs and the primary Codex model stay unchanged.',
    inputSchema: empty, annotations: localWrite,
  },
];

export async function callPicker(name, args, catalog) {
  const invalid = { error: 'invalid_arguments' };
  if (!args || typeof args !== 'object' || Array.isArray(args)) return invalid;
  try {
    if (name === 'set_collaborator') {
      if (Object.keys(args).length !== 1 || typeof args.model !== 'string' || !modelPattern.test(args.model)) return invalid;
      return await catalog.select(args.model);
    }
    if (Object.keys(args).length) return invalid;
    if (name === 'model_picker' || name === 'refresh_model_picker') return await catalog.picker();
    if (name === 'clear_collaborator') return await catalog.clear();
    return invalid;
  } catch (error) {
    return safeError(error);
  }
}
