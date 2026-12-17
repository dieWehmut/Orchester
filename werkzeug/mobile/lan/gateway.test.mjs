import test from 'node:test';
import assert from 'node:assert/strict';
import {createServer,request as httpRequest} from 'node:http';
import {hostname} from 'node:os';
import {routes,allowed,accept,discovery,status,statusPage,forward} from './gateway.mjs';

const links=[{address:'192.168.17.3',mask:'255.255.255.0'}];
const nonce='1234567890abcdef'.repeat(2);
const query={service:'orchester-lan',version:1,app:'Orchester',nonce};
const frame=change=>Buffer.from(JSON.stringify({...query,...change}));
const req=(url='/remote/v1/info',headers={})=>({
  url, method:'GET',socket:{localAddress:links[0].address,remoteAddress:'192.168.17.30'},
  headers:{host:'192.168.17.3:7337',...headers},
});
test('discover only a live requested service and never reflect unrelated fields',()=>{
  for(const [app,spec] of Object.entries(routes)){
    assert.equal(discovery(frame({app}),new Set()),undefined);
    const response=JSON.parse(discovery(frame({app,token:'private'}),new Set([app])));
    const {name,...fields}=response;
    assert.ok(name.length<=80);
    assert.deepEqual(fields,{...query,app,port:spec.port});
  }
  for(const change of [{version:2},{nonce:'xx'},{service:'other'},{app:'__proto__'},{app:'toString'}]){
    assert.equal(discovery(frame(change),new Set(['Orchester','__proto__','toString'])),undefined);
  }
  assert.equal(discovery(Buffer.alloc(513),new Set(['Orchester'])),undefined);
});
test('allow directly attached subnets and routed Tailscale only',()=>{
  for(const ip of ['127.0.0.1','100.64.0.1','100.127.255.254','192.168.17.254']) assert.ok(allowed(ip,links));
  for(const ip of ['100.63.255.254','100.128.0.1','192.168.16.1','10.0.0.1','1.1.1.1','::1']) assert.ok(!allowed(ip,links));
});
test('restrict requests to private authenticated mobile API routes',()=>{
  const check=(q,ws=false)=>accept(q,'Orchester',links,ws);
  assert.equal(check(req()),0);
  for(const path of ['/','/admin','/api/remote','/remote/v1/../admin','/remote/v1/%2e./admin','http://other/remote/v1/info']){
    assert.equal(check(req(path)),404);
  }
  assert.equal(check(req(undefined,{origin:'https://example.org'})),403);
  assert.equal(check(req(undefined,{host:'example.org'})),403);
  assert.equal(check(req(undefined,{upgrade:'websocket'}),true),403);
  assert.equal(check(req('/remote/v1/terminals/abc/ws',{upgrade:'websocket'}),true),0);
  for(let i=0;i<9;i++)assert.equal(check({...req('/remote/v1/pair'),method:'POST'}),i===8?429:0);
});
test('status page answers only GET and HEAD / under the same source Host and Origin checks',()=>{
  for(const [app,spec] of Object.entries(routes)){
    const page=(method,url='/')=>status({url,method,
      socket:{localAddress:links[0].address,remoteAddress:'192.168.17.30'},
      headers:{host:links[0].address+':'+spec.port}},app,links);
    assert.equal(page('GET'),0);
    assert.equal(page('HEAD'),0);
    assert.equal(page('GET','/?from=phone'),0);
    for(const method of ['POST','PUT','DELETE','OPTIONS']) assert.equal(page(method),404);
    for(const url of ['//','/index.html','/pairing','/admin','/remote/v1/info','/%2e','/\\']) assert.equal(page('GET',url),404);
    const base={url:'/',method:'GET',socket:{localAddress:links[0].address,remoteAddress:'192.168.17.30'}};
    assert.equal(status({...base,headers:{host:'example.org'}},app,links),403);
    assert.equal(status({...base,headers:{host:links[0].address+':'+spec.port,origin:'https://example.org'}},app,links),403);
    assert.equal(status({...base,socket:{...base.socket,remoteAddress:'1.1.1.1'},headers:{host:links[0].address+':'+spec.port}},app,links),403);
    assert.equal(status({...base,socket:{localAddress:'10.9.9.9',remoteAddress:'192.168.17.30'},headers:{host:'10.9.9.9:'+spec.port}},app,links),403);
  }
});
test('status page is a Chinese mobile page with address discovery releases and pairing notice only',()=>{
  for(const [app,spec] of Object.entries(routes)){
    const body=statusPage(app,'192.168.17.3',false,false);
    assert.ok(body.includes('lang="zh-CN"'));
    assert.ok(body.includes('name="viewport"'));
    assert.ok(body.includes('<title>'+app+' · 连接状态</title>'));
    assert.ok(body.includes('http://192.168.17.3:'+spec.port));
    assert.ok(body.includes('服务未开启'));
    assert.ok(body.includes('连接电脑'));
    assert.ok(body.includes('https://github.com/dieWehmut/'+app+'/releases'));
    assert.ok(body.includes('首次连接需要配对'));
    assert.ok(!body.includes('/pairing'));
    for(const secret of [hostname(),'令牌','token','配对码','27337','/home','werkzeug',String(spec.target)])
      assert.ok(!body.includes(secret),'page must not leak '+secret);
    const live=statusPage(app,'192.168.17.3',true,false);
    assert.ok(live.includes('服务在线'));
    assert.ok(!live.includes('服务未开启'));
    const local=statusPage(app,'127.0.0.1',true,true);
    assert.ok(local.includes('href="/pairing"'));
    assert.ok(local.includes('http://127.0.0.1:'+spec.port));
  }
});
test('forward serves GET and HEAD / locally while other routes stay restricted',async()=>{
  const loop=[{address:'127.0.0.1',mask:'255.0.0.0'}];
  const server=createServer((req,res)=>forward(req,res,'Orchester',loop));
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const port=server.address().port;
  const visit=(path,method='GET',headers={})=>new Promise((resolve,reject)=>{
    const call=httpRequest({hostname:'127.0.0.1',port,path,method,headers:{host:'127.0.0.1:'+routes.Orchester.port,...headers}},res=>{
      let body='';res.setEncoding('utf8');
      res.on('data',part=>body+=part).on('end',()=>resolve({code:res.statusCode,headers:res.headers,body}));
    });
    call.on('error',reject);call.end();
  });
  try{
    const page=await visit('/');
    const expected=statusPage('Orchester','127.0.0.1',false,true);
    assert.equal(page.code,200);
    assert.equal(page.body,expected);
    assert.equal(page.headers['content-type'],'text/html; charset=utf-8');
    assert.equal(page.headers['content-length'],String(Buffer.byteLength(expected)));
    assert.equal(page.headers['cache-control'],'no-store');
    assert.equal(page.headers['x-content-type-options'],'nosniff');
    assert.ok(page.headers['content-security-policy'].includes("default-src 'none'"));
    const head=await visit('/','HEAD');
    assert.equal(head.code,200);
    assert.equal(head.body,'');
    assert.equal(head.headers['content-length'],String(Buffer.byteLength(expected)));
    assert.equal((await visit('/admin')).code,404);
    const panel=await visit('/pairing');
    assert.equal(panel.code,200);
    assert.match(panel.body,/手机配对/);
    assert.equal((await visit('/pairing/show','POST')).code,403);
    assert.equal((await visit('/pairing','GET',{host:'evil.example'})).code,404);
    assert.equal((await visit('/','POST')).code,404);
    assert.equal((await visit('/remote/v1/info')).code,503);
    const foreign=await visit('/','GET',{origin:'https://example.org'});
    assert.equal(foreign.code,403);
    assert.equal(foreign.headers['cache-control'],'no-store');
    assert.equal((await visit('/','GET',{host:'evil.example'})).code,403);
  }finally{
    server.closeAllConnections();
    await new Promise(resolve=>server.close(resolve));
  }
});
test('client aborts destroy non-pairing upstream requests but still drain pairing replies',async()=>{
  const loop=[{address:'127.0.0.1',mask:'255.255.255.0'}];
  let backendClosed=null;
  const pairFinished=[];
  const backend=createServer((req,res)=>{
    if(req.method==='GET' && req.url==='/remote/v1/info'){res.writeHead(403);res.end();return}
    if(req.method==='GET' && req.url==='/remote/v1/agents'){
      res.writeHead(200,{'content-type':'application/octet-stream'});
      res.write('partial');
      const timer=setInterval(()=>res.write('more'),10);
      res.on('close',()=>{clearInterval(timer);backendClosed?.(res.writableEnded?'finished':'aborted')});
      return;
    }
    if(req.method==='POST' && req.url==='/remote/v1/pair'){
      let body='';req.on('data',part=>body+=part);
      req.on('end',()=>{
        res.writeHead(200,{'content-type':'application/json'});
        res.write('{"token":"t"');
        pairFinished.push(new Promise(resolve=>res.on('finish',resolve)));
        setTimeout(()=>res.end('}'),60);
      });
      return;
    }
    res.writeHead(404);res.end();
  });
  await new Promise(resolve=>backend.listen(0,'127.0.0.1',resolve));
  const previous=routes.Orchester.target;
  routes.Orchester.target=backend.address().port;
  const gateway=createServer((req,res)=>forward(req,res,'Orchester',loop));
  await new Promise(resolve=>gateway.listen(0,'127.0.0.1',resolve));
  const port=gateway.address().port;
  const call=(path,method='GET',payload,headers={})=>new Promise((resolve,reject)=>{
    const body=payload===undefined?undefined:Buffer.from(payload);
    const request=httpRequest({hostname:'127.0.0.1',port,path,method,
      headers:{host:'127.0.0.1:'+routes.Orchester.port,...(body?{'content-length':body.length,'content-type':'application/json'}:{}),...headers}},res=>{
      let text='';res.setEncoding('utf8');
      res.on('data',part=>text+=part).on('end',()=>resolve({status:res.statusCode,body:text?JSON.parse(text):null}));
    });
    request.on('error',reject);request.end(body);
  });
  const withTimeout=(promise,message)=>Promise.race([
    promise,
    new Promise((_,reject)=>{const timer=setTimeout(()=>reject(Error(message)),1000);timer.unref?.()}),
  ]);
  const abortAfterFirstChunk=(path,method,payload,headers={})=>new Promise((resolve,reject)=>{
    const body=payload===undefined?undefined:Buffer.from(payload);
    const request=httpRequest({hostname:'127.0.0.1',port,path,method,
      headers:{host:'127.0.0.1:'+routes.Orchester.port,...(body?{'content-length':body.length,'content-type':'application/json'}:{}),...headers}},res=>{
      res.once('data',()=>{res.destroy();resolve()});
    });
    request.on('error',()=>{});request.end(body);
  });
  try{
    let state;
    for(let i=0;i<100;i++){
      state=await call('/pairing/state','POST',undefined,{'x-orchester-desktop':'pairing-v1','content-length':0});
      if(state.body?.online)break;
      await new Promise(resolve=>setTimeout(resolve,20));
    }
    assert.equal(state.body?.online,true);
    const closed=new Promise(resolve=>{backendClosed=resolve});
    await abortAfterFirstChunk('/remote/v1/agents','GET');
    assert.equal(await withTimeout(closed,'aborted non-pairing upstream kept running'),'aborted',
      'aborted non-pairing responses must destroy the upstream request');
    await abortAfterFirstChunk('/remote/v1/pair','POST',JSON.stringify({code:'0123456789ab',device_name:'Phone'}),{'content-type':'application/json'});
    await withTimeout(Promise.all(pairFinished),'aborted pairing reply was not drained');
    assert.equal(pairFinished.length,1);
  }finally{
    routes.Orchester.target=previous;
    try{
      await call('/pairing/state','POST',undefined,{'x-orchester-desktop':'pairing-v1','content-length':0});
      await new Promise(resolve=>setTimeout(resolve,80));
    }catch{}
    gateway.closeAllConnections();backend.closeAllConnections();
    await new Promise(resolve=>gateway.close(resolve));
    await new Promise(resolve=>backend.close(resolve));
  }
});
