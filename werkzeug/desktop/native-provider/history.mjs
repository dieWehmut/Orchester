import { createReadStream } from 'node:fs'
import { mkdir, writeFile, realpath, access } from 'node:fs/promises'
import { createInterface } from 'node:readline'
import { homedir } from 'node:os'
import { basename, join, relative, isAbsolute } from 'node:path'

export const validThread = id => typeof id === 'string' && /^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/.test(id)
export function messages(turns) {
  const out = []
  for (const turn of turns) {
    if (turn.status !== 'completed') continue
    for (const item of turn.items) {
      let role, text
      if (item.type === 'userMessage') {
        role = 'user'
        text = item.content.filter(p => p.type === 'text').map(p => p.text).join('\n')
      } else if (item.type === 'agentMessage' && (item.phase == null || item.phase === 'final_answer')) {
        role = 'assistant'
        text = item.text
      }
      if (typeof text !== 'string' || !text.trim()) continue
      out.push({ role, content: text.slice(0, 4000).toWellFormed() })
    }
  }
  return out.slice(-12)
}

const time = t => t.items?.[0]?.startedAtMs ?? (t.startedAt || 0) * 1000
export function replay(turns, extras, descending = false) {
  if (!extras.length) return turns
  const known = new Set(turns.map(t => t.id))
  const merged = [...turns]
  for (const turn of extras) {
    if (!known.has(turn.id)) merged.push(turn)
    known.add(turn.id)
  }
  return merged.sort((a, b) => (descending ? -1 : 1) * (time(a) - time(b)))
}

// Restrict injected items to their original page. Native cursors always belong
// to the upstream server, so never invent a cursor or trim its own entries.
export function mergePage(page, extras, descending, cursor) {
  const rows = page.data
  if (!rows.length && cursor) return
  const visible = extras.filter(t => {
    const delta = row => (time(t) - time(row)) * (descending ? -1 : 1)
    return (!cursor || delta(rows[0]) >= 0) && (!page.nextCursor || delta(rows.at(-1)) <= 0)
  })
  page.data = replay(rows, visible, descending)
}

export function question(id, prompt, clientId, now = Date.now()) {
  return {
    id, rootTurnId: id, clientTurnId: null, status: 'inProgress', error: null,
    startedAt: Math.floor(now / 1000), completedAt: null, durationMs: null, itemsView: 'full',
    items: [{ type: 'userMessage', id: 'msg_orchester_' + now + '_' + id + '_u', clientId: clientId ?? null,
      content: [{ type: 'text', text: prompt, text_elements: [] }], startedAtMs: now, completedAtMs: now }]
  }
}

export function complete(turn, text, end = Date.now()) {
  const first = turn.items[0]
  return { ...turn, status: 'completed', completedAt: Math.floor(end / 1000),
    durationMs: Math.max(0, end - first.startedAtMs),
    items: [first, { type: 'agentMessage', id: first.id.slice(0, -1) + 'a', phase: 'final_answer',
      text, memoryCitation: null, delivery: null, moderation: null, questions: null,
      startedAtMs: end, completedAtMs: end }] }
}

export function inject(turn) {
  const [q, a] = turn.items
  return [
    { id: q.id, type: 'message', role: 'user', content: [{ type: 'input_text', text: q.content[0].text }] },
    { id: a.id, type: 'message', role: 'assistant', phase: 'final_answer', content: [{ type: 'output_text', text: a.text }] }
  ]
}

// thread/inject_items adds model-visible context, but the native turn list
// omits it. Reconstruct only our own pairs from the authoritative rollout.
// Store an empty marker, never a second copy of messages, paths or credentials.
export class History {
  #cache = new Map()
  constructor(home = process.env.CODEX_HOME || join(homedir(), '.codex')) {
    this.home = home
    this.dir = join(home, 'orchester-inline')
  }
  async mark(id) {
    if (!validThread(id)) throw new Error('bad thread')
    await mkdir(this.dir, { recursive: true, mode: 0o700 })
    await writeFile(join(this.dir, id), '', { flag: 'wx', mode: 0o600 }).catch(e => {
      if (e.code !== 'EEXIST') throw e
    })
  }
  forget(id) { this.#cache.delete(id) }
  async add(id, turn) {
    const existing = await this.#cache.get(id) || []
    this.#cache.set(id, Promise.resolve(replay(existing, [turn])))
  }
  async get(id, lookup) {
    if (!validThread(id)) return []
    if (!this.#cache.has(id)) {
      if (this.#cache.size >= 64) this.forget(this.#cache.keys().next().value)
      this.#cache.set(id, this.#read(id, lookup).catch(() => { this.forget(id); return [] }))
    }
    return this.#cache.get(id)
  }
  async #read(id, lookup) {
    try { await access(join(this.dir, id)) } catch { return [] }
    const thread = await lookup()
    if (thread.id !== id || !thread.path) throw new Error('unavailable thread')
    const path = await realpath(thread.path)
    const root = await realpath(join(this.home, 'sessions'))
    const rel = relative(root, path)
    if (rel.startsWith('..') || isAbsolute(rel) || !basename(path).endsWith('-' + id + '.jsonl')) throw new Error('unexpected thread file')
    const result = []
    let q
    for await (const line of createInterface({ input: createReadStream(path), crlfDelay: Infinity })) {
      if (!line.includes('msg_orchester_') || line.length > 4000000) continue
      let entry
      try { entry = JSON.parse(line) } catch { continue }
      const m = entry.payload
      if (entry.type !== 'response_item' || m?.type !== 'message') continue
      const match = /^msg_orchester_(\d{13})_([\da-f-]{36})_([ua])$/.exec(m.id)
      if (!match || !validThread(match[2]) || typeof m.content?.[0]?.text !== 'string') continue
      if (match[3] === 'u' && m.role === 'user') q = question(match[2], m.content[0].text, null, Number(match[1]))
      if (match[3] === 'a' && m.role === 'assistant' && q?.id === match[2]) {
        result.push(complete(q, m.content[0].text, Date.parse(entry.timestamp) || Number(match[1])))
        q = null
      }
    }
    return result
  }
}
