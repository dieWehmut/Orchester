// Explicit Windows smoke test with the installed Codex executable. Both
// providers are loopback fixtures. Never opens ChatGPT or uses real sessions.
import { test } from 'node:test'
import { createServer } from 'node:http'
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { join, resolve } from 'node:path'
import { mkdtemp, mkdir, writeFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { randomBytes } from 'node:crypto'
import assert from 'node:assert/strict'

const [stock, cli] = process.argv.slice(2)
const a = 'orchester-test-a-1234567812345678'
const b = 'orchester-test-b-1234567812345678'
test('real stdio protocol, two local routes, original thread, reload and first turn', {timeout:45000}, async t => {
  assert.ok(stock && cli, 'Pass the bundled codex.exe and built Orchester.Cli.exe paths')
  const root = await mkdtemp(join(tmpdir(), 'orchester-inline-'))
  const home = join(root, '.codex')
  await Promise.all(['.codex','.orchester','project','local','roaming','tmp'].map(x=>mkdir(join(root,x))))
  const token = randomBytes(32).toString('hex')
  const primary = [], external = []
  const server = createServer(async (req, res) => {
    let raw = ''
    for await (const part of req) raw += part
    if (req.headers['x-orchester-client'] === token) {
      assert.equal(req.headers.authorization, undefined)
      res.setHeader('Content-Type','application/json')
      if (req.url === '/v1/models') return res.end(JSON.stringify({models:[a,b].map(slug=>({
        slug, visibility:'list', display_name:slug.slice(10,16), description:'test'
      }))}))
      assert.equal(req.url, '/v1/responses')
      const body = JSON.parse(raw)
      external.push(body)
      const text = body.model === a ? '测试 4735' : 'echo ' + body.input.at(-2)?.content
      return res.end(JSON.stringify({status:'completed',output:[{
        type:'message',role:'assistant',content:[{type:'output_text',text}]
      }]}))
    }
    if (req.method === 'GET') return res.end('{"models":[]}')
    assert.equal(req.url, '/official/responses')
    assert.equal(req.headers.authorization, undefined)
    primary.push(JSON.parse(raw))
    const item = {type:'message',role:'assistant',id:'msg_'+primary.length,status:'completed',
      content:[{type:'output_text',text:'PRIMARY',annotations:[]}]}
    const response = {id:'resp_'+primary.length, object:'response', model:'gpt-5.4', created_at:1}
    const events = [
      {type:'response.created',response:{...response,status:'in_progress',output:[]}},
      {type:'response.output_item.added',output_index:0,item:{...item,status:'in_progress'}},
      {type:'response.output_item.done',output_index:0,item},
      {type:'response.completed',response:{...response,status:'completed',output:[item],
        usage:{input_tokens:1,output_tokens:1,total_tokens:2}}}
    ]
    res.writeHead(200, {'Content-Type':'text/event-stream'})
    res.end(events.map((e,i)=>'event: '+e.type+'\ndata: '+JSON.stringify({...e,sequence_number:i})+'\n\n').join(''))
  })
  await new Promise(ok=>server.listen(0,'127.0.0.1',ok))
  const port = server.address().port
  const cwd = join(root,'project')
  await writeFile(join(root,'.orchester','codex-gateway.json'),JSON.stringify({port,token}))
  await writeFile(join(home,'config.toml'),[
    'model_provider = "primary"', 'model = "gpt-5.4"', 'sandbox_mode = "read-only"',
    'check_for_update_on_startup = false','[analytics]','enabled = false',
    '[projects.'+JSON.stringify(cwd)+']','trust_level = "trusted"',
    '[model_providers.primary]', 'name = "primary"', 'wire_api = "responses"',
    'base_url = "http://127.0.0.1:'+port+'/official"', 'requires_openai_auth = false',
    'supports_websockets = false','request_max_retries = 0','stream_max_retries = 0'
  ].join('\n'))
  const {SystemRoot, COMSPEC, PATH} = process.env
  const env = {
    SystemRoot, COMSPEC, PATH, WINDIR:SystemRoot, USERPROFILE:root, HOME:root, CODEX_HOME:home,
    LOCALAPPDATA:join(root,'local'), APPDATA:join(root,'roaming'), TMP:join(root,'tmp'), TEMP:join(root,'tmp'),
    ORCHESTER_CODEX_STOCK:resolve(stock), HTTP_PROXY:'http://127.0.0.1:1', HTTPS_PROXY:'http://127.0.0.1:1',
    NO_PROXY:'localhost,127.0.0.1', OPENAI_BASE_URL:'http://127.0.0.1:1/v1'
  }
  let proc, output, n=0
  async function read() {
    const line = await output.next()
    assert.equal(line.done,false,'unexpected app-server exit')
    return JSON.parse(line.value)
  }
  async function call(method,params) {
    proc.stdin.write(JSON.stringify({id:++n,method,params})+'\n')
    for (;;) {
      const msg = await read()
      if (msg.id !== n) continue
      assert.equal(msg.error,undefined, JSON.stringify(msg.error))
      return msg.result
    }
  }
  async function start() {
    proc = spawn(resolve(cli),['-c','features.code_mode_host=true','app-server','--analytics-default-enabled'],
      {cwd,env,windowsHide:true,stdio:['pipe','pipe','ignore']})
    output = createInterface({input:proc.stdout,crlfDelay:Infinity})[Symbol.asyncIterator]()
    await call('initialize',{clientInfo:{name:'orchester_test',version:'1'},capabilities:{experimentalApi:true}})
    const list = await call('model/list',{includeHidden:true,limit:100,cursor:null})
    assert.deepEqual(list.data.slice(0,2).map(r=>r.id),[a,b])
    assert.ok(list.data.length>2)
  }
  async function stop() {
    if (!proc || proc.exitCode !== null) return
    const done = new Promise(resolve=>proc.once('exit',resolve))
    proc.stdin.end()
    await done
  }
  t.after(async () => {
    await stop()
    server.close()
    await rm(root,{recursive:true,force:true,maxRetries:5})
  })
  async function turn(threadId, model, text) {
    const {turn} = await call('turn/start',{threadId,model,input:[{type:'text',text,text_elements:[]}]})
    for (;;) {
      const event = await read()
      if (event.method !== 'turn/completed') continue
      assert.equal(event.params.threadId,threadId)
      assert.equal(event.params.turn.id,turn.id)
      assert.equal(event.params.turn.status,'completed')
      return event.params.turn.items.find(i=>i.type==='agentMessage')?.text
    }
  }
  await start()
  const {thread} = await call('thread/start',{cwd,model:'gpt-5.4'})
  const threadId = thread.id
  await turn(threadId,'gpt-5.4','first')
  await call('thread/settings/update',{threadId,model:a})
  assert.equal(await turn(threadId,null,'second'),'测试 4735')
  assert.equal(await turn(threadId,b,'third'),'echo 测试 4735')
  assert.deepEqual(external[0].input.map(i=>i.content),['first','PRIMARY','second'])
  assert.equal(primary.length,1)
  await call('thread/settings/update',{threadId,model:'gpt-5.4'})
  await turn(threadId,'gpt-5.4','fourth')
  assert.equal(primary.length,2)
  assert.match(JSON.stringify(primary[1].input),/echo 测试 4735/)
  await stop()
  await start()
  const resumed = await call('thread/resume',{threadId,initialTurnsPage:{limit:15,itemsView:'summary'}})
  assert.equal(resumed.thread.id,threadId)
  assert.equal(resumed.initialTurnsPage.data.length,4)
  const page = await call('thread/turns/list',{threadId,itemsView:'summary',sortDirection:'asc'})
  assert.deepEqual(page.data.map(t=>t.items[0].content[0].text),['first','second','third','fourth'])
  const fresh = await call('thread/start',{cwd,model:a})
  await turn(fresh.thread.id,a,'first custom')
  assert.deepEqual(external.at(-1).input,[{role:'user',content:'first custom'}])
  assert.equal(primary.length,2)
})
