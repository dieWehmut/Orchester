import test from 'node:test';
import assert from 'node:assert/strict';
import {routes,allowed,accept,discovery} from './gateway.mjs';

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
