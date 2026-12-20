import { randomUUID } from 'node:crypto'
import { isModel } from './gateway.mjs'
import { History, messages, replay, mergePage, validThread, question, complete, inject } from './history.mjs'

const pick = p => p.model || p.collaborationMode?.settings?.model
const custom = id => typeof id === 'string' && id.startsWith('orchester-')
const changes = new Set(['thread/start', 'thread/resume', 'thread/settings/update', 'thread/fork'])
const fail = (id, message) => ({ id, error: { code: -32602, message: 'Orchester · ' + message } })

function applySelection(value, model) {
  if (!model || !value) return
  value.model = model
  if (value.collaborationMode?.settings) value.collaborationMode.settings.model = model
}
function turnEntry(item, turnId) {
  return { item, turnId, startedAtMs: item.startedAtMs, completedAtMs: item.completedAtMs }
}

// Only the desktop client sees the extra model choices. The stock process
// remains the sole owner of the thread and all official inference.
export class Router {
  selected = new Map()
  active = new Map()
  paths = new Map()
  constructor({ gateway, rpc, emit, history = new History() }) {
    this.gateway = gateway
    this.rpc = rpc
    this.emit = emit
    this.history = history
  }
  notify(method, params) { this.emit({ method, params }) }
  read(threadId) {
    return this.rpc('thread/read', { threadId, includeTurns: false }).then(r => {
      if (r.thread.id !== threadId) throw new Error('thread mismatch')
      return r.thread
    })
  }
  extras(id) {
    return this.history.get(id, () => this.paths.has(id) ? { id, path: this.paths.get(id) } : this.read(id))
  }
  select(id, model) {
    if (!id || !model) return
    if (custom(model)) this.selected.set(id, model)
    else this.selected.delete(id)
  }
  // Return a request to forward, or handle it here without forwarding it.
  client(request) {
    const { method, params: p = {}, id } = request
    if (!method || id == null || !p) return request
    const tid = p.threadId
    const running = this.active.get(tid)
    const refuse = text => { this.emit(fail(id, text)) }
    if (running && method === 'turn/interrupt') {
      if (p.turnId !== running.turn.id || running.committing) return refuse('无法中断该轮。')
      running.controller.abort()
      this.emit({ id, result: {} })
      return
    }
    if (running && ['turn/start', 'turn/steer', 'turn/settings/update', 'thread/revert', 'thread/compact/start',
      'thread/queue/start', 'thread/inject_items'].includes(method)) return refuse('上一轮仍在运行。')
    const model = pick(p)
    if (custom(model) && !isModel(model)) return refuse('模型标识无效，请重新选择。')
    if (changes.has(method)) {
      if (!custom(model)) return request
      // Do not pass a third-party model name to the official model endpoint,
      // or change the provider bound to this thread.
      const params = { ...p }
      delete params.model
      delete params.collaborationMode
      delete params.effort
      return { ...request, params }
    }
    if (method === 'turn/addUserMessage' && (custom(model) || this.selected.has(tid))) {
      return refuse('此通道仅支持本地 Codex 文字对话。')
    }
    if (method === 'turn/start') {
      if (model && p.collaborationMode?.settings?.model && model !== p.collaborationMode.settings.model &&
          (custom(model) || custom(p.collaborationMode.settings.model))) return refuse('模型设置不一致，请重新选择。')
      this.select(tid, model)
      const selected = this.selected.get(tid)
      if (!selected) return request
      if (!validThread(tid)) return refuse('缺少有效的对话标识。')
      if (!Array.isArray(p.input) || p.input.some(part => part.type !== 'text' || typeof part.text !== 'string') ||
          p.outputSchema || p.toolOutput) return refuse('此模式仅支持文字对话，附件和工具任务请切回官方模型。')
      const prompt = p.input.map(part => part.text).join('\n')
      if (!prompt.trim() || prompt.length > 120000) return refuse('请发送 1 到 120000 个字符的文字。')
      void this.start(id, tid, selected, prompt, p.clientUserMessageId)
      return
    }
    if ((custom(model) || this.selected.has(tid)) &&
        ['thread/queue/add', 'thread/queue/start', 'turn/steer', 'turn/settings/update'].includes(method)) {
      return refuse('请等当前轮结束后再发消息。')
    }
    return request
  }

  event(message) {
    const { method, params: p } = message
    if (method === 'thread/settings/updated') applySelection(p.threadSettings, this.selected.get(p.threadId))
    if (method === 'thread/closed' || method === 'thread/deleted') {
      this.active.get(p.threadId)?.controller.abort()
      this.paths.delete(p.threadId)
      this.selected.delete(p.threadId)
      this.history.forget(p.threadId)
    }
    if (method === 'thread/started' && p.thread) applySelection(p.thread, this.selected.get(p.thread.id))
    return message
  }

  async result(request, response) {
    const { method, params } = request
    const p = params ?? {}
    const r = response.result
    if (!r) return response
    const thread = r.thread
    const tid = thread?.id || p.threadId
    if (method === 'model/list' && !p.cursor && (!p.modelProvider || p.modelProvider === 'openai')) {
      const rows = await this.gateway.models().catch(() => [])
      const ids = new Set(r.data.map(m => m.model))
      r.data.unshift(...rows.filter(m => !ids.has(m.model)))
    }
    if (thread?.path) this.paths.set(tid, thread.path)
    if (changes.has(method)) this.select(tid, pick(p))
    if (method === 'thread/revert') this.history.forget(tid)
    if (thread) {
      const selected = this.selected.get(tid)
      applySelection(thread, selected)
      if ('model' in r) applySelection(r, selected)
      const full = thread.turns?.length || p.includeTurns || (method === 'thread/resume' && !p.excludeTurns && !r.initialTurnsPage)
      if (r.initialTurnsPage || full) {
        const extras = await this.extras(tid)
        if (r.initialTurnsPage) mergePage(r.initialTurnsPage, extras, p.initialTurnsPage?.sortDirection !== 'asc', p.initialTurnsPage?.cursor)
        if (full) thread.turns = replay(thread.turns || [], extras)
      }
    }
    if (method === 'thread/turns/list') {
      mergePage(r, await this.extras(tid), p.sortDirection !== 'asc', p.cursor)
    }
    if (method === 'thread/items/list') {
      const extras = await this.extras(tid)
      const entries = extras.filter(t => !p.turnId || p.turnId === t.id)
        .flatMap(t => t.items.map(item => turnEntry(item, t.id)))
      const desc = p.sortDirection !== 'asc'
      const known = new Set(r.data.map(e => e.item.id))
      const first = r.data[0]?.startedAtMs
      const last = r.data.at(-1)?.startedAtMs
      const dir = desc ? -1 : 1
      if (entries.length) {
        r.data.push(...entries.filter(e => !known.has(e.item.id)
          && (!p.cursor || (e.startedAtMs - first) * dir >= 0)
          && (!r.nextCursor || (e.startedAtMs - last) * dir <= 0)))
        r.data.sort((a, b) => dir * (a.startedAtMs - b.startedAtMs))
      }
    }
    return response
  }

  item(threadId, turnId, item) {
    const entry = turnEntry(item, turnId)
    this.notify('item/started', { threadId, turnId, item: { ...item, completedAtMs: null }, startedAtMs: item.startedAtMs })
    this.notify('item/completed', { threadId, ...entry, contentTokenCount: null })
  }
  async start(id, threadId, model, prompt, clientId) {
    const turn = question(randomUUID(), prompt, clientId)
    const controller = new AbortController()
    const state = { turn, controller, committing: false }
    this.active.set(threadId, state)
    let accepted = false
    let final
    try {
      const thread = await this.read(threadId)
      if (thread.status?.type !== 'idle') {
        this.emit(fail(id, '请等待当前对话空闲后重试。'))
        return
      }
      if (thread.path) this.paths.set(threadId, thread.path)
      const page = await this.rpc('thread/turns/list', {
        threadId, itemsView: 'summary', sortDirection: 'desc', limit: 12
      })
      if (page.data.some(t => t.status === 'inProgress')) throw new Error('busy')
      const context = messages(replay(page.data.reverse(), await this.extras(threadId)))
      context.push({ role: 'user', content: prompt })
      controller.signal.throwIfAborted()
      const initial = { ...turn, items: [], itemsView: 'notLoaded' }
      accepted = true
      this.emit({ id, result: { turn: initial } })
      this.notify('thread/status/changed', { threadId, status: { type: 'active', activeFlags: [] } })
      this.notify('turn/started', { threadId, turn: initial })
      this.item(threadId, turn.id, turn.items[0])
      const text = await this.gateway.answer(model, context, controller.signal)
      controller.signal.throwIfAborted()
      const answered = complete(turn, text)
      // Another client may have started an official turn while the network request was in flight.
      if ((await this.read(threadId)).status?.type !== 'idle') throw new Error('busy')
      await this.history.mark(threadId)
      controller.signal.throwIfAborted()
      state.committing = true
      await this.rpc('thread/inject_items', { threadId, items: inject(answered) })
      await this.history.add(threadId, answered)
      this.item(threadId, turn.id, answered.items[1])
      final = answered
    } catch (e) {
      if (!accepted) {
        this.emit(fail(id, '无法读取当前对话，未向模型发送请求。'))
        return
      }
      const cancelled = controller.signal.aborted
      const status = /^HTTP \d{3}$/.test(e.message) ? ' (' + e.message + ')' : ''
      const message = state.committing ? 'Orchester · 收到回复但无法确认上下文写入，请检查原对话。'
        : 'Orchester · 提供商请求失败' + status + '，请检查桌面端和模型授权。未切换到 GPT。'
      final = { ...turn, completedAt: Math.floor(Date.now()/1000), durationMs: Date.now() - turn.items[0].startedAtMs,
        status: cancelled ? 'interrupted' : 'failed', error: cancelled ? null : { message, codexErrorInfo: null, additionalDetails: null } }
    } finally {
      this.active.delete(threadId)
      if (final) {
        this.notify('thread/status/changed', { threadId, status: { type: 'idle' } })
        this.notify('turn/completed', { threadId, turn: final })
      }
    }
  }
  close() {
    for (const state of this.active.values()) state.controller.abort()
  }
}
