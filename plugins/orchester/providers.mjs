import { setTimeout as delay } from 'node:timers/promises';
import { post, ProviderError } from './network.mjs';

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

function parseReply(raw, anthropic, key) {
  let reply;
  try {
    reply = JSON.parse(raw);
  } catch {
    throw new ProviderError('invalid_response');
  }
  if (!reply || reply.error) throw new ProviderError('invalid_response');
  const choice = reply.choices?.[0];
  const output = anthropic
    ? (Array.isArray(reply.content) && reply.content
      .filter(block => block?.type === 'text' && typeof block.text === 'string')
      .map(block => block.text).join('\n'))
    : choice?.message?.content;
  if (typeof output !== 'string' || !output.trim() || output.includes(key)) {
    throw new ProviderError('invalid_response');
  }
  if (output.length > 16384) throw new ProviderError('output_too_large');
  const inputTokens = count(anthropic ? reply.usage?.input_tokens : reply.usage?.prompt_tokens);
  const outputTokens = count(anthropic ? reply.usage?.output_tokens : reply.usage?.completion_tokens);
  const source = inputTokens === null && outputTokens === null ? 'unavailable' : 'provider';
  const truncated = anthropic ? reply.stop_reason === 'max_tokens' : choice.finish_reason === 'length';
  return { output, truncated, usage: { source, inputTokens, outputTokens } };
}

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
  const anthropic = info.protocol === 'anthropic';
  const headers = anthropic
    ? { 'x-api-key': key, 'anthropic-version': '2023-06-01' }
    : { authorization: 'Bearer ' + key };
  const raw = await post(endpoint, headers, {
    model: info.model, max_tokens: info.maxTokens, stream: false,
    messages: [{ role: 'user', content: JSON.stringify({ task, material }) }],
  }, signal);
  return parseReply(raw, anthropic, key);
}
