import { setTimeout as delay } from 'node:timers/promises';
import { post, ProviderError } from './network.mjs';

// Guard against accidentally including one of the plugin's own credentials
// in a task, a label, a version tag, or another provider's returned text.
// Every non-empty value is matched as a substring, regardless of length; an
// empty value never matches.
export function containsKey(value) {
  if (typeof value !== 'string' || !value) return false;
  return Object.keys(process.env).some(name => {
    if (!/^ORCHESTER_[A-Z0-9_]{1,64}_KEY$/.test(name)) return false;
    const key = process.env[name];
    return Boolean(key) && value.includes(key);
  });
}

async function simulate(alias, material, signal) {
  await delay(100, undefined, { signal });
  const chars = Array.from(material.trim());
  const output = alias === 'mock-author'
    ? '本地模拟作者（未调用模型）\n提要摘录：' + chars.slice(0, 80).join('') + (chars.length > 80 ? '…' : '')
    : '本地模拟审稿（未调用模型）\n选段共 ' + chars.length + ' 字符。' +
      (/\d/.test(material) ? '含数字，请核对来源和统计口径。' : '建议核对主要结论是否有依据。');
  return { output, usage: { source: 'simulated', inputTokens: 0, outputTokens: 0 } };
}

function count(value) {
  return Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function parseResponses({ status = 'completed', incomplete_details, output }) {
  const completed = status === 'completed' && incomplete_details == null;
  const truncated = status === 'incomplete' && incomplete_details?.reason === 'max_output_tokens';
  if ((!completed && !truncated) || !Array.isArray(output)) throw new ProviderError('invalid_response');

  const parts = [];
  for (const message of output) {
    if (message?.type !== 'message') continue;
    const { content, role = 'assistant', status: messageStatus = 'completed' } = message;
    if (role !== 'assistant' || !Array.isArray(content) ||
        (messageStatus !== 'completed' && messageStatus !== status)) {
      throw new ProviderError('invalid_response');
    }
    for (const part of content) {
      if (part?.type === 'refusal') throw new ProviderError('invalid_response');
      if (part?.type !== 'output_text') continue;
      if (typeof part.text !== 'string') throw new ProviderError('invalid_response');
      parts.push(part.text);
    }
  }
  return { output: parts.join(''), truncated };
}

function parseReply(raw, protocol, key) {
  let reply;
  try {
    reply = JSON.parse(raw);
  } catch {
    throw new ProviderError('invalid_response');
  }
  if (!reply || reply.error) throw new ProviderError('invalid_response');
  let output, truncated;
  if (protocol === 'responses') {
    ({ output, truncated } = parseResponses(reply));
  } else if (protocol === 'anthropic') {
    output = Array.isArray(reply.content) && reply.content
      .filter(block => block?.type === 'text' && typeof block.text === 'string')
      .map(block => block.text).join('\n');
    truncated = reply.stop_reason === 'max_tokens';
  } else {
    const choice = reply.choices?.[0];
    output = choice?.message?.content;
    truncated = choice?.finish_reason === 'length';
  }
  if (typeof output !== 'string' || !output.trim() || output.includes(key) || containsKey(output)) {
    throw new ProviderError('invalid_response');
  }
  if (output.length > 16384) throw new ProviderError('output_too_large');
  const chat = protocol === 'openai';
  const inputTokens = count(chat ? reply.usage?.prompt_tokens : reply.usage?.input_tokens);
  const outputTokens = count(chat ? reply.usage?.completion_tokens : reply.usage?.output_tokens);
  const source = inputTokens === null && outputTokens === null ? 'unavailable' : 'provider';
  return { output, truncated, usage: { source, inputTokens, outputTokens } };
}

// Accept any non-empty printable ASCII credential, including short values;
// containsKey guards all non-empty ORCHESTER_*_KEY values regardless of length.
function readKey(apiKeyEnv) {
  const key = process.env[apiKeyEnv];
  return key && /^[!-~]{1,4096}$/.test(key) ? key : undefined;
}

export function describeCollaborator({ info, apiKeyEnv }) {
  // Report only whether this process received a usable value. No outbound check.
  return info.simulated ? info : { ...info, keyConfigured: Boolean(readKey(apiKeyEnv)) };
}

export async function runProvider({ info, endpoint, apiKeyEnv }, { task, material }, signal) {
  if (info.simulated) return simulate(info.alias, material, signal);
  const key = readKey(apiKeyEnv);
  if (!key) throw new ProviderError('missing_or_invalid_key');
  const { protocol, model, maxTokens } = info;
  const headers = protocol === 'anthropic'
    ? { 'x-api-key': key, 'anthropic-version': '2023-06-01' }
    : { authorization: 'Bearer ' + key };
  const input = JSON.stringify({ task, material });
  const body = protocol === 'responses'
    ? { model, max_output_tokens: maxTokens, stream: false, store: false, input }
    : { model, max_tokens: maxTokens, stream: false, messages: [{ role: 'user', content: input }] };
  const raw = await post(endpoint, headers, body, signal);
  return parseReply(raw, protocol, key);
}
