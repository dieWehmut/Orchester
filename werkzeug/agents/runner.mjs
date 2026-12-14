import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {setTimeout as pause} from 'node:timers/promises';
import {prepare} from './environment.mjs';

export function save(file,value) {
  const next = file + '.tmp';
  fs.writeFileSync(next, JSON.stringify(value), {mode:0o600});
  fs.renameSync(next,file);
}
const running = p => p.status === 'running' || p.status === 'stopping';
export function pending(p) {return running(p) || p.status === 'queued' || p.queue?.length > 0}
export function view(state,name) {
  return {run:state.run, peak:state.peak, jobs:state.jobs, paused:state.paused, agents:
    state.agents.filter(p=>!name || p.name===name).map(({name,status,turn,session,last,reason,started,ended,queue,tools})=>
      ({name,status,turn,session,last,reason,started,ended,pending:queue.length,tools}))};
}
const mib = 1024*1024;
export function capacity(active,ceiling,free=os.freemem(),total=os.totalmem(),rss=0) {
  // Reserve room for the host and already active tools. This is a memory
  // budget for the next launch wave, never a fixed limit on agent count.
  const reserve = Math.min(total*0.20, 768*mib);
  const expected = Math.max(200*mib, rss*1.35);
  const count = Math.floor((free-reserve)/expected);
  return Math.max(0,Math.min(ceiling ? ceiling-active : Infinity,Math.max(active?0:1,count)));
}
function available() {
  try {
    const info = fs.readFileSync('/proc/meminfo','utf8');
    return Number(info.match(/^MemAvailable:\s+(\d+)/m)[1])*1024;
  } catch {return os.freemem()}
}
function rss(pid) {
  try { return Number(fs.readFileSync('/proc/'+pid+'/statm','utf8').split(' ')[1])*4096; }
  catch {return 0}
}
export function conflicts(a,b) {
  if (!a.write || !b.write) return false;
  const paths = t => (t.files.length ? t.files : ['.']).map(file=>path.resolve(t.cwd,file));
  const other = paths(b);
  return paths(a).some(x=>other.some(y=>x===y || x.startsWith(y+'/') || y.startsWith(x+'/')));
}
// Verify the group leader's lifetime before handling an interrupted dispatcher.
function startTime(pid) {
  if(!Number.isInteger(pid) || pid<=1)return;
  try { const stat=fs.readFileSync('/proc/'+pid+'/stat','utf8');
    return stat.slice(stat.lastIndexOf(')')+2).split(' ')[19]; } catch {return}
}
async function reap(p) {
  if(!p.birth || p.birth!==startTime(p.pid))return;
  for (const [signal,ms] of [['SIGINT',1800],['SIGTERM',2400],['SIGKILL',180]]) {
    if(p.birth!==startTime(p.pid))return;
    try {process.kill(-p.pid,signal)} catch {return}
    await pause(ms);
  }
}
function sanitize(msg) {
  return String(msg).replace(/\b(?:sk-|gh[opusr]_)[\w-]{12,}/g,'[redacted]')
    .replace(/((?:bearer|api[_-]?key|experimental_bearer_token)[\s:='"]+)[^\s"',}]+/ig,'$1[redacted]');
}

export async function work(dir) {
  const file = path.join(dir,'state.json');
  const state = JSON.parse(fs.readFileSync(file,'utf8'));
  const active = new Map();
  const inbox = path.join(dir,'inbox');
  let changed = true, shutting = false, budget = 0, nextSample = 0, cooldown = 0, throttleWave = 0, recoveredAt = 0;
  const log = (p,event,detail) => {
    changed = true;
    p.last=event;
    fs.appendFileSync(path.join(dir,p.name+'.jsonl'), JSON.stringify({
      at:Date.now(),turn:p.turn,event,...detail
    })+'\n', {mode:0o600});
  };
  function update() {if (changed) {save(file,state);changed=false}}
  function stop(p) {
    p.queue=[];
    const task=active.get(p);
    if (!task) {p.status='cancelled';p.ended=Date.now();log(p,'cancelled');return}
    if (p.status==='stopping') return;
    p.status='stopping';log(p,'stopping');
    const kill = sig => {
      if (!task.pid || active.get(p)!==task) return;
      try {process.kill(-task.pid,sig)} catch {}
    };
    kill('SIGINT');
    setTimeout(()=>kill('SIGTERM'),1800).unref();
    setTimeout(()=>kill('SIGKILL'),5000).unref();
  }
  function drain() {
    const requests=fs.readdirSync(inbox).filter(f=>f.endsWith('.json')).sort();
    for (const f of requests) {
      const name=path.join(inbox,f);
      const cmd=JSON.parse(fs.readFileSync(name,'utf8'));
      if (cmd.type==='add') {
        for (const task of cmd.tasks) {
          if (!state.agents.some(p=>p.name===task.name)) state.agents.push(task);
        }
      }
      for (const p of state.agents) {
        if (p.name!==cmd.name && cmd.name!=='*')continue;
        if (cmd.type==='interrupt' && pending(p)) stop(p);
        if (cmd.type==='send') {
          p.queue.push(cmd.prompt);
          if(!running(p))p.status='queued';
          log(p,'enqueued');
        }
      }
      changed=true;
      update();fs.unlinkSync(name);
    }
  }
  function launch(p,cli) {
    const prompt=p.queue.shift();
    p.turn++;p.status='running';p.started=Date.now();p.ended=null;p.reason=null;p.tools=0;
    const mode=p.write?'workspace-write':'read-only';
    const args=['exec',...cli.args,'--sandbox',mode,'--skip-git-repo-check','--json'];
    if(p.session)args.push('resume',p.session);
    else if(p.fork)args.push('fork',p.fork);
    args.push('-');
    const mask=process.umask(0o022);
    let child;
    try {child=spawn('codex',args,{cwd:p.cwd,env:cli.env,detached:true,stdio:['pipe','pipe','pipe']})}
    finally {process.umask(mask)}
    p.pid=child.pid;p.birth=startTime(child.pid);
    active.set(p,child);state.peak=Math.max(state.peak,active.size);
    log(p,'started',{mode});
    let completed=false,failure='',stderr='',throttled=false;
    child.on('error',e=>{failure=e.code || 'launch error'});
    child.stdin.on('error',()=>{});
    child.stderr.setEncoding('utf8');
    child.stderr.on('data',s=>{stderr=(stderr+s).slice(-2048)});
    const lines=createInterface({input:child.stdout,crlfDelay:Infinity});
    lines.on('line',line=>{
      let e;
      try { e=JSON.parse(line) }catch{return}
      if(e.type==='thread.started' && /^[a-f0-9-]{36}$/i.test(e.thread_id)) {
        p.session=e.thread_id;log(p,'thread.started',{session:p.session});
      } else if(e.type==='item.started' && e.item?.type==='command_execution') {
        p.tools++;changed=true;p.last='command';
      } else if(e.type==='item.completed' && e.item?.type==='agent_message') {
        log(p,'message',{text:sanitize(e.item.text)});
      } else if(e.type==='turn.completed') {
        completed=true;log(p,e.type,{usage:e.usage});
      } else if(e.type==='turn.failed' || e.type==='error') {
        const msg=String(e.error?.message || e.message || '');
        if(/\b429\b|rate limit|too many requests/i.test(msg)) {
          throttled=true;
          const now=Date.now();
          if(now>=cooldown){
            throttleWave=now-recoveredAt>120000?1:throttleWave+1;
            const retry=Math.min(120000,10000*2**(throttleWave-1));
            recoveredAt=cooldown=now+retry+Math.floor(Math.random()*2500);
          }
        }
        if(e.type==='turn.failed')failure=throttled?'rate limit':'turn failed';
      }
    });
    child.once('close',(code,signal)=>{
      active.delete(p);delete p.pid;delete p.birth;
      const stopped=p.status==='stopping';
      const ok=!stopped && code===0 && completed && !failure;
      if(!ok && !stopped){
        // Never echo CLI stderr, which may contain complete configuration lines.
        p.reason=failure || (/config\.toml|configuration/i.test(stderr)?'configuration error':signal || 'exit '+code);
      }
      p.ended=Date.now();
      p.status=stopped?'cancelled':ok?'completed':'failed';
      log(p,p.status,{durationMs:p.ended-p.started,reason:p.reason});
      if(p.queue.length)p.status='queued';
      nextSample=0;
    });
    const scope=p.write ? '只改动这些文件：'+p.files.join('、') : '仅做只读检查，不修改文件。';
    child.stdin.end(['你是并行团队成员 '+p.name+'，负责一项小任务。',scope,
      '不提交或推送，不切分支，不再委派。不要读取凭据。完成后直接汇报结果和验证依据。',prompt].join('\n'));
  }
  const cancel=()=>{shutting=true;for(const p of state.agents)if(pending(p))stop(p)};
  process.on('SIGINT',cancel);process.on('SIGTERM',cancel);
  let cli;
  try{
    // flock guarantees that only one dispatcher owns the state for this run.
    await Promise.all(state.agents.filter(running).map(async p=>{
      await reap(p);
      delete p.pid;delete p.birth;
      p.status=p.queue.length?'queued':'failed';p.reason='interrupted dispatcher';p.ended=Date.now();log(p,'failed');
    }));
    drain();
    if(!state.agents.some(pending))return;
    cli=prepare(dir,state.lean);
    while(true){
      if(!shutting)drain();
      const now=Date.now();
      if(now>=nextSample){
        let peak=0;
        for(const child of active.values())peak=Math.max(peak,rss(child.pid));
        budget=capacity(active.size,state.jobs,available(),os.totalmem(),peak);
        if(now<cooldown)budget=0;
        // Refill gradually after throttling. Do not resubmit any prior write.
        if(now>=cooldown && now-recoveredAt<10000)budget=Math.min(budget,1+Math.floor((now-recoveredAt)/1600));
        nextSample=now+1200;
      }
      const paused=now<cooldown?'rate limit':budget<=0 && !state.jobs?'memory':null;
      if(paused!==state.paused){state.paused=paused;changed=true}
      for(const p of state.agents){
        if(shutting || paused || budget<=0 || (state.jobs && active.size>=state.jobs))break;
        if(p.status!=='queued' || Array.from(active.keys()).some(other=>conflicts(p,other)))continue;
        launch(p,cli);budget--;
      }
      update();
      if(!state.agents.some(pending))break;
      await pause(120);
    }
  }catch(e){
    for (const p of state.agents)if(pending(p)){
      if(active.has(p)) stop(p);
      else{p.queue=[];p.status='failed';p.reason='dispatcher setup';log(p,'failed')}
    }
    while(active.size)await pause(100);
    throw e;
  }finally{
    state.paused=null;changed=true;update();
    if(cli)cli.close();
  }
}
