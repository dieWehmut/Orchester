import test from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { Router } from '../router.mjs'
const A = randomUUID(), B = randomUUID()
const QA = 'orchester-qa-1234567890abcdef'
const QB = 'orchester-qb-1234567890abcdef'
const text = text => [{ type: 'text', text }]
function setup(answer = async () => '回复') {
  const out = [], calls = [], sent = [], turns = new Map()
  const pending = []
  const router = new Router({
    gateway: {
      async models() { return [{ model: QA }, { model: QB }] },
      async answer(...args) { sent.push(args); return answer(...args) }
    },
    history: {
      async get(id) { return turns.get(id) || [] },
      async mark() {},
      async add(id, turn) { turns.set(id, [...turns.get(id) || [], turn]) }
    },
    async rpc(method, params) {
      calls.push({ method, params })
      if (method === 'thread/read') return { thread: { id: params.threadId, status: { type: 'idle' } } }
      if (method === 'thread/turns/list') return { data: [] }
      if (method === 'thread/inject_items') return {}
      throw new Error('unexpected call')
    },
    emit(e) {
      out.push(e)
      if (e.method === 'turn/completed') pending.shift()?.(e.params.turn)
    }
  })
  function request(method, params) { return { method, params, id: randomUUID() } }
  function run(prompt, model, threadId = A) {
    const result = new Promise(resolve => pending.push(resolve))
    assert.equal(router.client(request('turn/start', { model, threadId, input: text(prompt) })), undefined)
    return result
  }
  return { router, out, calls, sent, request, run }
}

test('catalog keeps the official default and never adds models twice', async () => {
  const { router, request } = setup()
  const reply = { result: { data: [{ model: 'gpt', isDefault: true }], nextCursor: 'page-2' } }
  for (let i=0; i<2; i++) await router.result(request('model/list', { modelProvider: 'openai' }), reply)
  assert.deepEqual(reply.result.data.map(r => r.model), [QA, QB, 'gpt'])
  assert.equal(reply.result.data.filter(r=>r.isDefault).length, 1)
  assert.equal(reply.result.nextCursor, 'page-2')
})
test('non-text input never reaches either provider or the app server', () => {
  const { router, out, calls, sent, request } = setup()
  const value = router.client(request('turn/start', { threadId: A, model: QA, input: [{type:'image', url:'image'}] }))
  assert.equal(value, undefined)
  assert.ok(out[0].error)
  assert.equal(calls.length + sent.length, 0)
})
test('two providers reuse one thread, with native events and automatic context', async () => {
  const { router, out, calls, sent, request, run } = setup()
  const select = request('thread/settings/update', { threadId: A, model: QA })
  assert.equal(router.client(select).params.model, undefined)
  await router.result(select, { result: {} })
  const foreign = request('turn/start', { threadId: B, input: text('other') })
  assert.equal(router.client(foreign), foreign)
  const t1 = await run('中文提问')
  const t2 = await run('again', QB)
  assert.equal(t1.status, 'completed')
  assert.equal(t2.status, 'completed')
  assert.notEqual(t1.id, t2.id)
  assert.deepEqual(sent.map(s=>s[0]), [QA, QB])
  assert.deepEqual(sent[1][1].map(m => m.content), ['中文提问', '回复', 'again'])
  assert.equal(calls.filter(c => c.method === 'thread/inject_items').length, 2)
  assert.ok(calls.every(c => c.params.threadId === A))
  assert.equal(out.filter(e => e.method === 'item/completed').length, 4)
  const goBack = request('turn/start', { threadId: A, model: 'gpt', input: text('direct') })
  assert.equal(router.client(goBack), goBack)
  const next = request('turn/start', { threadId: A, input: text('still direct') })
  assert.equal(router.client(next), next)
})
test('tool and request material cannot be forwarded as conversation text', async () => {
  const { router, out, sent, request } = setup()
  const finished = new Promise(resolve => {
    const emit = router.emit
    router.emit = m => { emit(m); if (m.method === 'turn/completed') resolve() }
  })
  router.client(request('turn/start', { threadId: A, collaborationMode: { settings: { model: QA } },
    additionalContext: ['hidden'], responsesapiClientMetadata: { test:'hidden' }, input:text('only me') }))
  await finished
  assert.deepEqual(sent[0][1], [{role:'user', content:'only me'}])
  assert.ok(out.some(e => e.method === 'turn/completed'))
})
test('errors stay in the same turn, without response body, context write or fallback', async () => {
  const { run, out, calls } = setup(async () => { throw new Error('sensitive provider detail') })
  assert.equal((await run('request', QA)).status, 'failed')
  assert.ok(!JSON.stringify(out).includes('sensitive provider detail'))
  assert.ok(!calls.some(c => c.method === 'thread/inject_items' || c.method === 'turn/start'))
})
test('interrupt is scoped to this turn and ignores a late resolution', async () => {
  let finish
  const { run, router, out, request, calls } = setup(() => new Promise(r => { finish = r }))
  const done = run('pending', QA)
  await new Promise(r=>setImmediate(r))
  const turnId = out.find(e => e.method === 'turn/started').params.turn.id
  assert.equal(router.client(request('turn/start', { threadId: A, model: 'gpt' })), undefined)
  assert.ok(out.at(-1).error)
  router.client(request('turn/interrupt', { threadId: A, turnId }))
  finish('late answer')
  assert.equal((await done).status,'interrupted')
  assert.ok(!calls.some(c => c.method === 'thread/inject_items'))
})
