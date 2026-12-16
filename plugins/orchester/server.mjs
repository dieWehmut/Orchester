import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { createCatalog } from './catalog.mjs';
import { createDelegation, tools as delegationTools } from './delegation.mjs';
import { callPicker, pickerResource, pickerTools } from './picker.mjs';

const tools = [...delegationTools, ...pickerTools];
const catalog = createCatalog();
const service = createDelegation(catalog);
const versions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
const maxBatch = 50;
let version;

function error(id, code, message) {
  return { jsonrpc: '2.0', id, error: { code, message } };
}

async function handleRequest(request) {
  const { id, method, params } = request ?? {};
  if (request?.jsonrpc !== '2.0' || typeof method !== 'string') {
    return error(null, -32600, 'Invalid request');
  }
  if (id === undefined) return; // Never run tools from a notification.
  if (!Number.isSafeInteger(id) && !(typeof id === 'string' && id.length <= 256)) {
    return error(null, -32600, 'Invalid id');
  }
  const reply = result => ({ jsonrpc: '2.0', id, result });
  if (method === 'ping') return reply({});
  if (method === 'initialize') {
    if (typeof params?.protocolVersion !== 'string') return error(id, -32602, 'Invalid protocol version');
    version = versions.includes(params.protocolVersion) ? params.protocolVersion : versions[0];
    return reply({
      protocolVersion: version, capabilities: { tools: {}, resources: {} },
      serverInfo: { name: 'orchester', version: '0.4.0' },
    });
  }
  // Newer hosts probe for discovery before falling back to the initialize handshake.
  if (method === 'server/discover') return error(id, -32601, 'Method not found');
  if (!version) return error(id, -32002, 'Server not initialized');
  if (method === 'tools/list') return reply({ tools });
  if (method === 'resources/list') return reply({ resources: [pickerResource] });
  if (method === 'resources/templates/list') return reply({ resourceTemplates: [] });
  if (method === 'resources/read') {
    if (typeof params?.uri !== 'string' || Object.keys(params).some(k => !['uri', '_meta'].includes(k))) {
      return error(id, -32602, 'Invalid resource parameters');
    }
    const { uri, mimeType } = pickerResource;
    if (params.uri !== uri) return error(id, -32002, 'Resource not found');
    try {
      const text = readFileSync(new URL('./model-picker.html', import.meta.url), 'utf8');
      const ui = { prefersBorder: false, csp: { connectDomains: [], resourceDomains: [] } };
      return reply({ contents: [{ uri, mimeType, text, _meta: { ui } }] });
    } catch {
      return error(id, -32603, 'Picker unavailable');
    }
  }
  if (method !== 'tools/call') return error(id, -32601, 'Method not found');
  if (!tools.some(tool => tool.name === params?.name) ||
      Object.keys(params).some(k => !['name', 'arguments', '_meta'].includes(k))) {
    return error(id, -32602, 'Invalid tool or parameters');
  }
  const args = params.arguments === undefined ? {} : params.arguments;
  const data = pickerTools.some(tool => tool.name === params.name)
    ? await callPicker(params.name, args, catalog)
    : await service.call(params.name, args);
  const result = {
    content: [{ type: 'text', text: JSON.stringify(data) }],
    isError: Boolean(data.error && !data.jobId),
  };
  if (version >= '2025-06-18') result.structuredContent = data;
  return reply(result);
}

async function handle(line) {
  let request;
  try {
    request = JSON.parse(line);
  } catch {
    return error(null, -32700, 'Parse error');
  }
  if (!Array.isArray(request)) return handleRequest(request);
  if (!request.length) return error(null, -32600, 'Invalid request');
  if (request.length > maxBatch) return error(null, -32600, 'Batch too large');
  const responses = [];
  for (const item of request) {
    const response = await handleRequest(item);
    if (response) responses.push(response);
  }
  return responses.length ? responses : undefined;
}

async function serve() {
  // Bound memory even when an oversized line arrives in fragments without a newline.
  const line = Buffer.alloc(256 * 1024);
  let length = 0;
  for await (const chunk of process.stdin) {
    let start = 0;
    while (start < chunk.length) {
      const end = chunk.indexOf(10, start);
      const stop = end === -1 ? chunk.length : end;
      if (length < line.length) chunk.copy(line, length, start, stop);
      length += stop - start;
      if (end === -1) break;
      start = end + 1;
      if (!length) continue;
      const response = length > line.length
        ? error(null, -32600, 'Message too large')
        : await handle(line.toString('utf8', 0, length));
      length = 0;
      if (response && !process.stdout.write(JSON.stringify(response) + '\n')) {
        await once(process.stdout, 'drain');
      }
    }
  }
}

process.stdout.on('error', () => process.stdin.destroy());
try {
  await serve();
} finally {
  service.close();
}
