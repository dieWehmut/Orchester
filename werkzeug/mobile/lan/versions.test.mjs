import test from 'node:test';
import assert from 'node:assert/strict';
import { checkDesktop, compare, select, installed } from './versions.mjs';

const tag = (version,extra={}) => ({ tag_name:'desktop-v'+version, draft:false, prerelease:false,
  html_url:'https://github.com/dieWehmut/Orchester/releases/tag/desktop-v'+version,
  published_at:'2026-12-01T00:00:00Z', ...extra });
const reply = body => ({ status:200, headers:new Headers(), text:async()=>body });
const stream = body => ({ status:200, headers:new Headers(), body });
const json = value => reply(JSON.stringify(value));
const fresh = () => ({ cache:new Map(), now:()=>0, detect:()=>undefined });

test('semver precedence including numeric ordering and pre-release rules',()=>{
  assert.equal(compare('0.1.13','0.1.9'),1);
  assert.equal(compare('0.2.0','0.10.0'),-1);
  assert.equal(compare('1.0.0','1.0.0'),0);
  assert.equal(compare('1.0.0-alpha','1.0.0'),-1);
  assert.equal(compare('1.0.0-alpha.2','1.0.0-alpha.10'),-1);
  assert.equal(compare('1.0.0-2','1.0.0-10'),-1);
  assert.equal(compare('1.0.0-alpha','1.0.0-1'),1);
  assert.equal(compare('1.0.0-alpha.1','1.0.0-alpha'),1);
  assert.throws(()=>compare('1.0','1.0.0'),/bad_version/);
});

test('select keeps stable desktop releases and ranks them by semver',()=>{
  const best = select('Orchester',[
    tag('0.1.9'), tag('0.1.13'), tag('0.2.0',{draft:true}), tag('0.3.0',{prerelease:true}),
    { tag_name:'android-v9.9.9', draft:false, prerelease:false,
      html_url:'https://github.com/dieWehmut/Orchester/releases/tag/android-v9.9.9' },
    { tag_name:'desktop-v9.9.9-android', draft:false, prerelease:false,
      html_url:'https://github.com/dieWehmut/Orchester/releases/tag/desktop-v9.9.9-android' },
    tag('0.1.14',{html_url:'https://evil.example/x'}),
    tag('0.1.15',{html_url:'https://github.com/dieWehmut/Entwurf/releases/tag/desktop-v0.1.15'}),
    tag('0.1.16',{html_url:'https://github.com/dieWehmut/Orchester/releases/download/desktop-v0.1.16/a.exe'}),
    tag('0.1.17',{html_url:'https://github.com/dieWehmut/Orchester/releases/tag/desktop-v0.1.17?x=1'}),
    tag('0.1.18',{draft:'false'}),
    null, 'junk',
  ]);
  assert.equal(best.version,'0.1.13');
  assert.equal(best.url,'https://github.com/dieWehmut/Orchester/releases/tag/desktop-v0.1.13');
  assert.equal(select('Orchester',[]),undefined);
  assert.equal(select('Orchester',[{ tag_name:'android-v1.0.0', draft:false, prerelease:false,
    html_url:'https://github.com/dieWehmut/Orchester/releases/tag/android-v1.0.0' }]),undefined);
});

test('checkDesktop compares against the shipped version and pins the request',async()=>{
  const calls=[];
  const fetchImpl = async (url,options)=>{ calls.push([url,options]); return json([tag('9.9.9'),tag('0.1.13')]); };
  const result = await checkDesktop('Orchester',{ fetch:fetchImpl, ...fresh() });
  assert.deepEqual(result,{ current:installed.Orchester, latest:'9.9.9', available:true,
    url:'https://github.com/dieWehmut/Orchester/releases/tag/desktop-v9.9.9', published:'2026-12-01T00:00:00Z' });
  assert.equal(calls.length,1);
  assert.equal(calls[0][0],'https://api.github.com/repos/dieWehmut/Orchester/releases?per_page=100');
  assert.equal(calls[0][1].redirect,'error');
  assert.ok(calls[0][1].signal instanceof AbortSignal);
  assert.ok(!('authorization' in calls[0][1].headers));
  const cached = new Map([['Orchester',{at:0,promise:Promise.resolve(select('Orchester',[tag('0.1.13')]))}]]);
  const same = await checkDesktop('Orchester',{ fetch:fetchImpl, ...fresh(), cache:cached });
  assert.equal(same.available,false);
  assert.equal(same.latest,'0.1.13');
  assert.equal(calls.length,1);
});

test('checkDesktop trusts a Windows file version only when it parses as semver',async()=>{
  const fetchImpl = async()=>json([tag('9.9.9')]);
  const four = await checkDesktop('Orchester',{ fetch:fetchImpl, ...fresh(), detect:()=>'9.9.9.0' });
  assert.equal(four.current,installed.Orchester);
  assert.equal(four.available,true);
  const clean = await checkDesktop('Orchester',{ fetch:fetchImpl, ...fresh(), detect:()=>'9.9.9' });
  assert.equal(clean.current,'9.9.9');
  assert.equal(clean.available,false);
  const junk = await checkDesktop('Entwurf',{ ...fresh(), detect:()=>'garbage',
    fetch:async()=>json([{ ...tag('9.9.8'), html_url:'https://github.com/dieWehmut/Entwurf/releases/tag/desktop-v9.9.8' }]) });
  assert.equal(junk.current,installed.Entwurf);
  assert.equal(junk.available,true);
});

test('no stable desktop release raises no_release and failures are not cached',async()=>{
  let count=0;
  const empty = async()=>{ count++; return json([
    { tag_name:'android-v1.0.0', draft:false, prerelease:false,
      html_url:'https://github.com/dieWehmut/Orchester/releases/tag/android-v1.0.0' },
    tag('2.0.0',{prerelease:true})]); };
  const options = { fetch:empty, ...fresh() };
  await assert.rejects(checkDesktop('Sandkasten',options),/no_release/);
  await assert.rejects(checkDesktop('Sandkasten',options),/no_release/);
  assert.equal(count,2);
  const bad = { fetch:async()=>({ status:403, headers:new Headers(), text:async()=>'' }), ...fresh() };
  await assert.rejects(checkDesktop('Selbstlauf',bad),/release_lookup_failed/);
  await assert.rejects(checkDesktop('Selbstlauf',bad),/release_lookup_failed/);
});

test('oversized and malformed responses are rejected',async()=>{
  const declared = { status:200, headers:new Headers({'content-length':String(1024*1024+1)}), text:async()=>'' };
  await assert.rejects(checkDesktop('Orchester',{ fetch:async()=>declared, ...fresh() }),/response_too_large/);
  await assert.rejects(checkDesktop('Orchester',{ fetch:async()=>reply('x'.repeat(1024*1024+1)), ...fresh() }),/response_too_large/);
  async function* drip(){ yield Buffer.from('['); yield Buffer.alloc(1024*1024,120); }
  await assert.rejects(checkDesktop('Orchester',{ fetch:async()=>stream(drip()), ...fresh() }),/response_too_large/);
  await assert.rejects(checkDesktop('Orchester',{ fetch:async()=>reply('not json'), ...fresh() }),/bad_response/);
});

test('cache serves repeats, expires, and coalesces concurrent checks',async()=>{
  let count=0, clock=0;
  const fetchImpl = async()=>{ count++; return json([tag('0.1.14')]); };
  const options = { fetch:fetchImpl, ...fresh(), cache:new Map(), now:()=>clock };
  await checkDesktop('Orchester',options);
  await checkDesktop('Orchester',options);
  assert.equal(count,1);
  clock = 300000;
  await checkDesktop('Orchester',options);
  assert.equal(count,2);
  let release;
  const gate = new Promise(resolve=>{ release=resolve; });
  const slow = async()=>{ count++; return gate.then(()=>json([
    { ...tag('0.1.15'), html_url:'https://github.com/dieWehmut/Entwurf/releases/tag/desktop-v0.1.15' }])); };
  const shared = { fetch:slow, ...fresh(), cache:new Map(), now:()=>0 };
  const both = Promise.all([checkDesktop('Entwurf',shared),checkDesktop('Entwurf',shared)]);
  release();
  const [a,b] = await both;
  assert.equal(a.latest,'0.1.15');
  assert.deepEqual(a,b);
  assert.equal(count,3);
});

test('unknown apps are rejected before any request',async()=>{
  const fetchImpl = ()=>{ throw Error('must not fetch'); };
  for (const app of ['Unknown','__proto__','toString','orchester'])
    await assert.rejects(checkDesktop(app,{ fetch:fetchImpl, ...fresh() }),/unknown_app/);
});

test('requests time out through the abort signal',async()=>{
  const fetchImpl = (url,{signal})=>new Promise((resolve,reject)=>{
    signal.addEventListener('abort',()=>reject(signal.reason ?? Error('aborted')));
  });
  await assert.rejects(checkDesktop('Selbstlauf',{ fetch:fetchImpl, ...fresh(), timeout:20 }));
});
