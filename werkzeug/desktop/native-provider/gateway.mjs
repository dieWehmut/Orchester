// Orchester's loopback Responses gateway. No Codex headers or provider secrets.
import { request } from 'node:http'
import { lstat, readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { homedir } from 'node:os'

export const isModel = id => typeof id === 'string' && /^orchester-[a-zA-Z0-9][\w.-]{0,63}-[a-f0-9]{16}$/.test(id)

async function credentials() {
  const file = join(homedir(), '.orchester', 'codex-gateway.json')
  const stat = await lstat(file)
  if (!stat.isFile() || stat.size > 1024) throw new Error('invalid pairing')
  const { port, token } = JSON.parse(await readFile(file, 'utf8'))
  if (!Number.isInteger(port) || port < 1024 || port > 65535 ||
      typeof token !== 'string' || !/^[a-fA-F0-9]{64}$/.test(token)) throw new Error('invalid pairing')
  return { port, token }
}

function call({ port, token }, path, body, signal) {
  const data = body ? Buffer.from(JSON.stringify(body)) : null
  return new Promise((resolve, reject) => {
    const headers = { Host: 'localhost:' + port, 'x-orchester-client': token }
    if (data) Object.assign(headers, { 'Content-Type': 'application/json', 'Content-Length': data.length })
    const req = request({
      hostname: '127.0.0.1', port, path, headers, agent: false,
      method: data ? 'POST' : 'GET', signal
    }, res => {
      if (res.statusCode !== 200) {
        res.destroy()
        reject(new Error('HTTP ' + res.statusCode))
        return
      }
      const chunks = []
      let size = 0
      res.on('error', reject)
      res.on('data', chunk => {
        size += chunk.length
        if (size > (data ? 16 << 20 : 512 << 10)) res.destroy(new Error('reply too large'))
        else chunks.push(chunk)
      })
      res.on('end', () => {
        try { resolve(JSON.parse(Buffer.concat(chunks).toString('utf8'))) }
        catch { reject(new Error('invalid JSON')) }
      })
    })
    req.on('error', reject)
    req.end(data)
  })
}

export function gateway(pair = credentials) {
  async function list(auth) {
    const { models } = await call(auth, '/v1/models', null, AbortSignal.timeout(1500))
    const seen = new Set()
    const rows = []
    for (const m of models) {
      if (!isModel(m.slug) || seen.has(m.slug) || m.visibility !== 'list' ||
          typeof m.display_name !== 'string' || !m.display_name.trim() || /[\x00-\x1f]/.test(m.display_name)) continue
      seen.add(m.slug)
      rows.push({
        model: m.slug, id: m.slug, displayName: m.display_name.trim().slice(0, 150),
        description: String(m.description).slice(0, 240) + ' · 发送当前文字和最近 12 条对话文本，不调用工具',
        isDefault: false, hidden: false, inputModalities: ['text'], supportsPersonality: false,
        defaultReasoningEffort: 'none', supportedReasoningEfforts: [{ reasoningEffort: 'none', description: '提供商默认' }],
        additionalSpeedTiers: [], serviceTiers: [], availableAccessPrograms: [], upgrade: null,
        availabilityNux: null, upgradeInfo: null, defaultServiceTier: null, modelSpecialty: null, multiAgentVersion: null
      })
    }
    return rows
  }
  return {
    async models() { return list(await pair()) },
    async answer(model, input, signal) {
      const auth = await pair()
      const rows = await list(auth)
      if (!rows.some(m => m.id === model)) throw new Error('model unavailable')
      const response = await call(auth, '/v1/responses', {
        model, input, store: false, stream: false
      }, AbortSignal.any([signal, AbortSignal.timeout(180000)]))
      if (response.status && response.status !== 'completed') throw new Error('incomplete')
      const text = response.output.filter(m => m.type === 'message' && m.role === 'assistant')
        .flatMap(m => m.content).filter(part => part.type === 'output_text' && typeof part.text === 'string')
        .map(part => part.text).join('\n')
      if (!text.trim() || text.length > 500000) throw new Error('invalid reply')
      return text
    }
  }
}
