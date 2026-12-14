#!/usr/bin/env node
// Local named Codex tasks. One WSL launch for an entire batch.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {fileURLToPath} from 'node:url';
import {setTimeout as pause} from 'node:timers/promises';
import {work,save,view,pending} from './runner.mjs';

process.umask(0o077);
process.stdout.on('error',error=>{
  if(error.code==='EPIPE')process.exit(0);
  throw error;
});
const home=path.join(process.env.XDG_STATE_HOME || path.join(os.homedir(),'.local/state'),'orchester-fleet');
const self=fileURLToPath(import.meta.url);
const print=x=>process.stdout.write(JSON.stringify(x)+'\n');
const read=p=>JSON.parse(fs.readFileSync(p,'utf8'));
const valid=/^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$/;
function check(ok,message){if(!ok)throw Error(message)}
function input(name) {
  const data=fs.readFileSync(!name || name==='-' ? 0 : name,'utf8').replace(/^\uFEFF/,'');
  try{return JSON.parse(data)}catch{throw Error('Expected a UTF-8 JSON task array')}
}
function normalize(batch,prior=[]) {
  const names=new Set(prior.map(p=>p.name));
  check(Array.isArray(batch) && batch.length,'Empty task list');
  return batch.map(task=>{
    check(task && typeof task.name==='string' && valid.test(task.name) && !names.has(task.name),'Invalid or duplicate agent name');
    names.add(task.name);
    check(typeof task.prompt==='string' && task.prompt.trim(),'Empty prompt for '+task.name);
    const cwd=fs.realpathSync(task.cwd || '.');
    check(fs.statSync(cwd).isDirectory(),'Not a directory');
    check(task.fork==null || /^[0-9a-f-]{36}$/i.test(task.fork),'Expected a Codex thread UUID');
    check(!task.files || Array.isArray(task.files),'files must be an array');
    const files=(task.files || []).map(item=>{
      check(typeof item==='string' && !path.isAbsolute(item),'Expected relative file names');
      const rel=path.relative(cwd,path.resolve(cwd,item));
      check(rel && rel!=='..' && !rel.startsWith('../'),'Files must be inside the project');
      return rel;
    });
    const write=task.write===true;
    check(!write || files.length,'List the files owned by each write task');
    return {name:task.name,cwd,write,files,fork:task.fork,queue:[task.prompt],status:'queued',turn:0};
  });
}
function dispatch(dir){
  const out=fs.openSync(path.join(dir,'worker.log'),'a',0o600);
  const proc=spawn('/usr/bin/flock',['-o',path.join(dir,'dispatch.lock'),process.execPath,self,'_work',path.basename(dir)],
    {detached:true,stdio:['ignore',out,out]});
  fs.closeSync(out);proc.unref();
}
function queued(dir){return fs.readdirSync(path.join(dir,'inbox')).some(f=>f.endsWith('.json'))}
async function wait(dir,watch,timeout) {
  const begin=Date.now();
  let previous='';
  while(true){
    const inbox=queued(dir);
    const state=read(path.join(dir,'state.json'));
    const done=!inbox && !state.agents.some(pending);
    const info=view(state);
    if ((watch || done) && JSON.stringify(info)!==previous) {
      print(info);previous=JSON.stringify(info);
    }
    if (done) {
      if (state.agents.some(p=>p.status!=='completed'))process.exitCode=1;
      return;
    }
    if(timeout && Date.now()-begin>=timeout*1000){if(!watch)print(info);process.exitCode=124;return}
    await pause(300);
  }
}
async function main(args) {
  const cmd=args.shift();
  const flag=n=>{const i=args.indexOf(n);if(i<0)return false;args.splice(i,1);return true};
  const count=(n,alt)=>{const i=args.indexOf(n);if(i<0)return alt;
    const val=Number(args.splice(i,2)[1]);check(Number.isSafeInteger(val)&&(n==="--offset"?val>=0:val>0),'Invalid '+n);return val};
  if(!cmd || cmd==='help' || cmd==='--help'){
    console.log('fleet start|run tasks.json|- [--jobs N] [--lean]\n'+
      'fleet list | status RUN [NAME] | wait RUN [--watch] [--timeout SECONDS]\n'+
      'fleet messages RUN NAME [--offset N] [--limit N] | send RUN NAME PROMPT|-\n'+
      'fleet add RUN tasks.json|- | interrupt RUN NAME|--all');
    return;
  }
  fs.mkdirSync(home,{recursive:true,mode:0o700});
  const spec=fs.lstatSync(home);
  check(spec.isDirectory() && spec.uid===process.getuid() && (spec.mode&0o077)===0,'Fleet directory must be private');
  const initial=cmd==='run'||cmd==='start';
  if(cmd==='list'){
    for(const id of fs.readdirSync(home).sort().reverse()){
      const f=path.join(home,id,'state.json');
      if(!fs.existsSync(f))continue;
      const v=read(f);
      print({run:id,created:v.created,total:v.agents.length,active:v.agents.filter(pending).length,peak:v.peak});
    }
    return;
  }
  const run=initial ? Date.now()+'-'+randomUUID().slice(0,8) : args.shift();
  check(/^\d{13}-[a-f0-9]{8}$/.test(run),'Invalid run ID');
  const dir=path.join(home,run);
  const file=path.join(dir,'state.json');
  if(initial){
    const lean=flag('--lean'),jobs=count('--jobs',null),watch=flag('--watch'),timeout=count('--timeout',0);
    const agents=normalize(input(args.shift()));
    fs.mkdirSync(dir,{mode:0o700});
    fs.mkdirSync(path.join(dir,'inbox'));
    save(file,{run,created:Date.now(),agents,lean,jobs,peak:0,paused:null});
    dispatch(dir);print({run,total:agents.length,jobs:jobs || 'auto'});
    if(cmd==='run')await wait(dir,watch,timeout);
    return;
  }
  check(fs.existsSync(file),'Unknown run');
  if(cmd==='_work')return await work(dir);
  if(cmd==='wait')return await wait(dir,flag('--watch'),count('--timeout',0));
  const state=read(file);
  const name=cmd==='add'?null:args.shift();
  if(cmd==='status' && !name)return print(view(state));
  check(cmd==='add' || (cmd==='interrupt' && name==='--all') || state.agents.some(p=>p.name===name),'Unknown agent');
  if(cmd==='status')return print(view(state,name));
  if(cmd==='messages'){
    const f=path.join(dir,name+'.jsonl');
    const data=fs.existsSync(f)?fs.readFileSync(f,'utf8'):'';
    const messages=data.split('\n').slice(0,-1).map(JSON.parse);
    const skip=count('--offset',0),limit=count('--limit',messages.length);
    for(const item of messages.slice(skip,skip+limit))print(item);
    return;
  }
  const request={type:cmd,name:name==='--all'?'*':name};
  if(cmd==='send'){
    const prompt=args.length && args[0]!=='-'?args.join(' '):fs.readFileSync(0,'utf8');
    check(prompt.trim(),'Empty follow-up');
    request.prompt=prompt;
  }else if(cmd==='add')request.tasks=normalize(input(args.shift()),state.agents);
  else check(cmd==='interrupt','Unknown command');
  const next=path.join(dir,'inbox',Date.now()+'-'+randomUUID()+'.json');
  save(next,request);dispatch(dir);print({run,action:cmd,name});
}
main(process.argv.slice(2)).catch(e=>{
  console.error(e.code || e.message);
  process.exitCode=1;
});
