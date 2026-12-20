import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { gateway } from '../gateway.mjs'

const model = 'orchester-test-1234567812345678'
const token = 'a'.repeat(64)
async function setup(t, handler) {
  const calls = []
  const server = createServer(async (req, res) => {
    let raw = ''
    for await (const part of req) raw += part
    calls.push({ url:req.url, headers:req.headers, data:raw ? JSON.parse(raw) : null })
    res.setHeader('Content-Type','application/json')
    if (req.url === '/v1/models') {
      const row = { slug:model, display_name:'Test', visibility:'list', description:'fixture' }
      res.end(JSON.stringify({ models: [row, row, {...row,slug:'gpt-6'}] }))
    } else handler(res)
  })
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve))
  t.after(() => server.close())
  const port = server.address().port
  return { client:gateway(async () => ({port,token})), calls, port }
}
test('only the approved Responses model reaches loopback with its paired header', async t => {
  const { client, calls, port } = await setup(t, res => res.end(JSON.stringify({
    status:'completed', output:[
      { type:'reasoning', text:'not visible' },
      { type:'message', role:'assistant', content:[{type:'output_text', text:'中文回复'}] }
    ]
  })))
  const input = [{role:'user',content:'测试'}]
  const models = await client.models()
  assert.equal(models.length,1)
  assert.equal(models[0].isDefault,false)
  assert.equal(await client.answer(model,input,new AbortController().signal),'中文回复')
  for (const {headers} of calls) {
    assert.equal(headers.host,'localhost:'+port)
    assert.equal(headers['x-orchester-client'],token)
    assert.equal(headers.authorization,undefined)
    assert.equal(headers.cookie,undefined)
  }
  assert.deepEqual(calls.at(-1).data,{model, input, store:false, stream:false})
})
test('revoked grants cannot send a third-party prompt', async t => {
  const {client,calls} = await setup(t, res => res.end())
  await assert.rejects(client.answer(model+'0',[],new AbortController().signal), /unavailable/)
  assert.deepEqual(calls.map(c=>c.url),['/v1/models'])
})
test('redirects never receive credentials or a prompt', async t => {
  const {client,calls} = await setup(t,res => {
    res.writeHead(307, { Location:'/other' })
    res.end()
  })
  await assert.rejects(client.answer(model,[],new AbortController().signal),/HTTP 307/)
  assert.deepEqual(calls.map(c=>c.url),['/v1/models','/v1/responses'])
})
