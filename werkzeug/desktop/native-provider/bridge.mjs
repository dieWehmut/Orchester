// Private inherited pipes only. No listening port, persisted RPC log or web proxy.
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { randomUUID } from 'node:crypto'
import { gateway } from './gateway.mjs'
import { Router } from './router.mjs'

const [exe, ...args] = process.argv.slice(2)
const child = spawn(exe, args, { stdio: ['pipe','pipe','inherit'], windowsHide: true })
const pending = new Map()
const forwarded = new Map()
const observed = new Set(['thread/start', 'thread/resume', 'thread/fork', 'thread/read',
  'thread/turns/list', 'thread/items/list', 'thread/settings/update', 'thread/revert', 'model/list'])
const write = (stream, line) => stream.write(line + '\n')
const emit = message => write(process.stdout, JSON.stringify(message))
const upstream = message => write(child.stdin, JSON.stringify(message))

function rpc(method, params) {
  const id = 'orchester.' + randomUUID()
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      pending.delete(id)
      reject(new Error('app-server timeout'))
    }, 30000)
    pending.set(id, response => {
      clearTimeout(timeout)
      if (method === 'thread/turns/list' && response.error?.code === -32600 &&
          response.error.message?.startsWith('thread ' + params.threadId + ' is not materialized yet;')) {
        resolve({ data: [] })
      } else if (response.error) reject(new Error('app-server rejected request'))
      else resolve(response.result)
    })
    upstream({ id, method, params })
  })
}
const router = new Router({ gateway: gateway(), rpc, emit })

function client(line) {
  const req = JSON.parse(line)
  const outgoing = router.client(req)
  if (!outgoing) return
  if (observed.has(req.method) && req.id != null) forwarded.set(req.id, req)
  if (outgoing === req) write(child.stdin, line)
  else upstream(outgoing)
}

async function server(line) {
  const msg = JSON.parse(line)
  if (msg.method) {
    if (msg.method === 'thread/settings/updated' || msg.method === 'thread/started' ||
        msg.method === 'thread/closed' || msg.method === 'thread/deleted') emit(router.event(msg))
    else write(process.stdout, line)
    return
  }
  if (pending.has(msg.id)) {
    const done = pending.get(msg.id)
    pending.delete(msg.id)
    done(msg)
    return
  }
  const request = forwarded.get(msg.id)
  if (!request) {
    if (!String(msg.id).startsWith('orchester.')) write(process.stdout, line)
    return
  }
  forwarded.delete(msg.id)
  try { emit(await router.result(request, msg)) }
  catch { emit({ id: msg.id, error: { code: -32603, message: 'Orchester · 无法处理客户端响应' } }) }
}

function stop() {
  router.close()
  child.stdin.end()
  setTimeout(() => child.kill(), 5000).unref()
}
function fail() {
  process.exitCode = 1
  process.stdin.destroy()
  stop()
}
for (const stream of [process.stdout, child.stdin, child.stdout]) stream.on('error', fail)
child.on('error', fail)
child.on('close', code => {
  router.close()
  process.stdin.destroy()
  for (const done of pending.values()) done({ error: true })
  pending.clear()
  process.exitCode ||= code ?? 1
})
const incoming = createInterface({ input: process.stdin, crlfDelay: Infinity })
incoming.on('line', line => {
  try { client(line) } catch { fail() }
})
incoming.on('close', stop)
createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', line => {
  server(line).catch(fail)
})
process.on('SIGTERM', stop)
process.on('SIGINT', stop)
