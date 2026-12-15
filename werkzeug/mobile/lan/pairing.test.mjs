// Contract tests for the loopback-only pairing panel and the QR payload builder.
// Fixed clock and plain request stubs. No sockets, desktop services or live QR needed.
import test from 'node:test';
import assert from 'node:assert/strict';
import {localPanel,buildPayload,servePanel} from './pairing.mjs';

const ports={Orchester:7337,Entwurf:48124,Sandkasten:18082,Selbstlauf:48921};
const codes={Orchester:'0123456789ab',Entwurf:'012345',Sandkasten:'0123456789abcdef'.repeat(4),Selbstlauf:'012345'};
const NOW=1800000000000, IP='192.168.1.2', LIFE=60000;
const req=(app,socket={},headers={})=>({
  url:'/pairing', method:'GET',
  socket:{remoteAddress:'127.0.0.1',localAddress:'127.0.0.1',...socket},
  headers:{host:'127.0.0.1:'+ports[app],...headers},
});
const build=(app,ip=IP,code=codes[app],expiresAt=NOW+LIFE)=>buildPayload(app,ip,code,expiresAt,NOW);
const reject=(app,ip=IP,code=codes[app],expiresAt=NOW+LIFE)=>assert.throws(()=>buildPayload(app,ip,code,expiresAt,NOW));

test('localPanel opens only for the exact loopback URL of each app',()=>{
  for(const app of Object.keys(ports)) assert.equal(localPanel(req(app),app),true);
});

test('localPanel rejects any non-loopback peer or interface',()=>{
  for(const address of ['192.168.1.30','10.0.0.5','::1','::ffff:127.0.0.1',undefined]){
    assert.equal(localPanel(req('Orchester',{remoteAddress:address}),'Orchester'),false);
    assert.equal(localPanel(req('Orchester',{localAddress:address}),'Orchester'),false);
  }
});

test('localPanel demands the literal 127.0.0.1 host header with the app port',()=>{
  for(const host of ['localhost:7337','LOCALHOST:7337','127.0.0.1','127.0.0.1:7338','127.0.0.1:07337',
    '127.0.0.1:7337 ',' 127.0.0.1:7337','127.0.0.1:7337/','[::1]:7337','user@127.0.0.1:7337',
    '127.0.0.1:7337, evil.example',undefined])
    assert.equal(localPanel(req('Orchester',{},{host}),'Orchester'),false);
  for(const [app,port] of Object.entries(ports))
    for(const other of Object.values(ports)) if(other!==port)
      assert.equal(localPanel(req(app,{},{host:'127.0.0.1:'+other}),app),false);
});

test('localPanel refuses unknown or inherited app names',()=>{
  for(const app of ['orchester','Orchester ','','Unknown','__proto__','toString','constructor',null,undefined])
    assert.equal(localPanel(req('Orchester'),app),false);
});

test('buildPayload emits exactly the five pairing fields for every app',()=>{
  for(const [app,port] of Object.entries(ports)){
    const payload=build(app);
    assert.deepEqual(payload,{v:1,app,address:'http://'+IP+':'+port,code:codes[app],expiresAt:NOW+LIFE});
    assert.deepEqual(Object.keys(payload).sort(),['address','app','code','expiresAt','v']);
    assert.deepEqual(JSON.parse(JSON.stringify(payload)),payload);
  }
});

test('buildPayload accepts private LAN IPv4 boundaries and pins the app port',()=>{
  for(const ip of ['10.0.0.1','10.255.255.254','172.16.0.1','172.31.255.254','192.168.0.1','192.168.255.254'])
    assert.equal(build('Orchester',ip).address,'http://'+ip+':7337');
  assert.equal(build('Selbstlauf','172.20.3.4').address,'http://172.20.3.4:48921');
});

test('buildPayload rejects public, special, malformed or non-IPv4 addresses',()=>{
  for(const ip of ['8.8.8.8','127.0.0.1','169.254.1.2','100.64.1.2','224.0.0.1','0.0.0.0',
    '255.255.255.255','11.0.0.1','172.15.0.1','172.32.0.1','192.169.0.1','example.org','pc',
    '::1','[::1]','::ffff:192.168.1.2','10.1','192.168.01.2','010.1.1.1','192.168.1.256',
    '192.168.1.2.','192.168.1.2:7337','http://192.168.1.2',' 192.168.1.2','192.168.1.2 ','',123,null])
    reject('Orchester',ip);
  assert.throws(()=>buildPayload('Orchester',undefined,codes.Orchester,NOW+LIFE,NOW));
});

test('buildPayload enforces the code format of each app',()=>{
  for(const code of ['0123456789a','0123456789abc','0123456789AB','0123456789ag','0123456789ab ','',
    '012345',codes.Sandkasten,123456789012,null,{}]) reject('Orchester',IP,code);
  assert.throws(()=>buildPayload('Orchester',IP,undefined,NOW+LIFE,NOW));
  for(const app of ['Entwurf','Selbstlauf'])
    for(const code of ['01234','0123456','01234a',' 012345','012345 ','',codes.Orchester,123456,null])
      reject(app,IP,code);
  for(const code of [codes.Sandkasten.slice(1),codes.Sandkasten+'a',codes.Sandkasten.toUpperCase(),
    codes.Sandkasten.slice(0,63)+'g',codes.Orchester,'012345',null]) reject('Sandkasten',IP,code);
});

test('buildPayload refuses expired or over-ten-minute lifetimes and non-integer stamps',()=>{
  for(const expiresAt of [NOW-1,NOW,NOW+600001,NOW+600000.5,NaN,Infinity,-Infinity,
    String(NOW+LIFE),null,Number.MAX_SAFE_INTEGER+2]) reject('Orchester',IP,codes.Orchester,expiresAt);
  assert.throws(()=>buildPayload('Orchester',IP,codes.Orchester,undefined,NOW));
  assert.equal(build('Orchester',IP,codes.Orchester,NOW+1).expiresAt,NOW+1);
  assert.equal(build('Orchester',IP,codes.Orchester,NOW+600000).expiresAt,NOW+600000);
});

test('buildPayload refuses unknown or inherited app names',()=>{
  for(const app of ['orchester','Orchester ','','Unknown','__proto__','toString','constructor',null,undefined])
    reject(app,IP,codes.Orchester);
});

test('buildPayload defaults now to the wall clock',()=>{
  const now=Date.now();
  assert.equal(buildPayload('Orchester',IP,codes.Orchester,now+LIFE).expiresAt,now+LIFE);
  assert.throws(()=>buildPayload('Orchester',IP,codes.Orchester,now-1000));
  assert.throws(()=>buildPayload('Orchester',IP,codes.Orchester,now+700000));
});

async function panel(request, online=false) {
  let status, body, starts=0;
  const response={ writeHead(value){status=value}, end(json){body=JSON.parse(json)} };
  await servePanel(request,response,'Orchester',[{address:IP,wifi:true}],online,async()=>{
    starts++;
    return {code:codes.Orchester,expiresAt:Date.now()+30000};
  });
  return {status,body,starts};
}
function desktop(url,headers={},socket={}){
  return {...req('Orchester',socket,{'x-orchester-desktop':'pairing-v1','x-pairing-address':IP,...headers}),method:'POST',url};
}

test('the native settings panel lists addresses without issuing codes or starting offline services',async()=>{
  const {status,body,starts}=await panel(desktop('/pairing/state'));
  assert.equal(status,200);
  assert.deepEqual(body,{online:false,used:false,app:'Orchester',port:7337,ips:[IP],wifi:[IP]});
  assert.equal(starts,0);
});
test('only an intentional local reveal can recover a stopped backend',async()=>{
  const {status,body,starts}=await panel(desktop('/pairing/show'));
  assert.equal(status,200);
  assert.equal(starts,1);
  assert.equal(body.code,codes.Orchester);
  assert.ok(body.cells.length>100);
  for(const headers of [
    {'x-orchester-desktop':'wrong'}, {origin:'null'}, {origin:'http://127.0.0.1:7337'},
    {'sec-fetch-site':'none'}, {'sec-fetch-site':'cross-site'}, {'transfer-encoding':'chunked'},
    {'content-length':'42'}, {'x-pairing-address':'10.1.2.3'},
  ]){
    const blocked=await panel(desktop('/pairing/show',headers));
    assert.ok(blocked.status>=400);
    assert.equal(blocked.starts,0);
  }
  assert.equal((await panel(desktop('/pairing/show',{}, {remoteAddress:IP}))).status,404);
});

test('a legacy Entwurf host needs explicit migration without leaking stale codes',async()=>{
  const request={...req('Entwurf',{}, {'x-orchester-desktop':'pairing-v1','x-pairing-address':IP}),
    method:'POST',url:'/pairing/renew'};
  for(const [data,expected,statusCode] of [
    [{restartRequired:true},'legacy_host',409],
    [{expiresAt:Date.now()-1},'expired',410],
    [{expired:true},'expired',410],
  ]){
    let status,body;
    const response={writeHead(value){status=value},end(json){body=JSON.parse(json)}};
    await servePanel(request,response,'Entwurf',[{address:IP}],true,async(app,renew)=>{
      assert.equal(app,'Entwurf');assert.equal(renew,true);
      return {code:codes.Entwurf,...data};
    });
    assert.equal(status,statusCode);
    assert.deepEqual(body,{error:expected});
  }
});
