// Contract tests for the loopback-only pairing panel and the QR payload builder.
// Fixed clock and plain request stubs. No sockets, desktop services or live QR needed.
import test,{after} from 'node:test';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {existsSync,mkdirSync,mkdtempSync,readFileSync,rmSync,statSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';

// Keep persisted invitation state out of the real user state directory.
const stateRoot=mkdtempSync(join(tmpdir(),'orchester-lan-test-'));
process.env.XDG_STATE_HOME=stateRoot;
const laneStateDir=join(stateRoot,'orchester-lan');
const stateFile=join(laneStateDir,'pairing-used.json');
const resetState=()=>rmSync(laneStateDir,{recursive:true,force:true});
after(()=>rmSync(stateRoot,{recursive:true,force:true}));
const {localPanel,buildPayload,servePanel,consumePairing}=await import('./pairing.mjs');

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

const EXP=Math.ceil((Date.now()+300000)/1000)*1000;
const NEW_CODE='fedcba987654', NEW_EXP=EXP+60000;
const digestOf=(app,code,expiresAt)=>createHash('sha256').update(app+'\0'+code+'\0'+expiresAt).digest('hex');
const fixed=(code,expiresAt=EXP)=>async()=>({code,expiresAt});
let freshCount=0;
const freshPairing=()=>import('./pairing.mjs?fresh='+(++freshCount));
async function panelWith(module,request,readPanel,online=false){
  let status, body;
  const response={writeHead(value){status=value},end(json){body=JSON.parse(json)}};
  await module.servePanel(request,response,'Orchester',[{address:IP,wifi:true}],online,readPanel);
  return {status,body};
}

test('host-reported used or closed invitations are never re-served',async()=>{
  for(const [data,error] of [[{used:true},'used'],[{closed:true},'closed']]){
    const module=await freshPairing();
    let status,body;
    const response={writeHead(value){status=value},end(json){body=JSON.parse(json)}};
    await module.servePanel(desktop('/pairing/show'),response,'Orchester',[{address:IP,wifi:true}],true,async()=>data);
    assert.equal(status,410);
    assert.deepEqual(body,{error});
  }
});

test('a used invitation stays blocked after the pairing module state is rebuilt',async()=>{
  resetState();
  const first=await freshPairing();
  const shown=await panelWith(first,desktop('/pairing/show'),fixed(codes.Orchester));
  assert.equal(shown.status,200);
  assert.equal(shown.body.code,codes.Orchester);
  first.consumePairing('Orchester',codes.Orchester,EXP);
  const raw=readFileSync(stateFile,'utf8');
  assert.ok(!raw.includes(codes.Orchester),'raw pairing code must not be persisted');
  assert.deepEqual(JSON.parse(raw),{version:1,used:{[digestOf('Orchester',codes.Orchester,EXP)]:'Orchester'}});
  if(process.platform!=='win32'){
    assert.equal(statSync(laneStateDir).mode & 0o777,0o700);
    assert.equal(statSync(stateFile).mode & 0o777,0o600);
  }
  const restarted=await freshPairing();
  const blocked=await panelWith(restarted,desktop('/pairing/show'),fixed(codes.Orchester));
  assert.equal(blocked.status,410);
  assert.deepEqual(blocked.body,{error:'used'});
  const state=await panelWith(restarted,desktop('/pairing/state'),fixed(codes.Orchester));
  assert.equal(state.status,200);
  assert.equal(state.body.used,true);
});

test('renew clears a used invitation and makes the rotated code usable',async()=>{
  resetState();
  const first=await freshPairing();
  first.consumePairing('Orchester',codes.Orchester,EXP);
  const restarted=await freshPairing();
  assert.equal((await panelWith(restarted,desktop('/pairing/show'),fixed(codes.Orchester))).status,410);
  const renewed=await panelWith(restarted,desktop('/pairing/renew'),async(app,renew)=>{
    assert.equal(app,'Orchester');assert.equal(renew,true);
    return {code:NEW_CODE,expiresAt:NEW_EXP};
  });
  assert.equal(renewed.status,200);
  assert.equal(renewed.body.code,NEW_CODE);
  assert.deepEqual(JSON.parse(readFileSync(stateFile,'utf8')),{version:1,used:{}});
  const again=await panelWith(restarted,desktop('/pairing/show'),fixed(NEW_CODE,NEW_EXP));
  assert.equal(again.status,200);
  assert.equal(again.body.code,NEW_CODE);
  assert.equal((await panelWith(restarted,desktop('/pairing/state'),fixed(NEW_CODE))).body.used,false);
  restarted.consumePairing('Orchester',NEW_CODE,NEW_EXP);
  const third=await freshPairing();
  assert.equal((await panelWith(third,desktop('/pairing/show'),fixed(NEW_CODE,NEW_EXP))).status,410);

  resetState();
  const same=await freshPairing();
  same.consumePairing('Orchester',codes.Orchester,EXP);
  const other=await freshPairing();
  const rotated=await panelWith(other,desktop('/pairing/renew'),fixed(codes.Orchester));
  assert.equal(rotated.status,200);
  assert.equal(rotated.body.code,codes.Orchester);
  assert.equal((await panelWith(other,desktop('/pairing/show'),fixed(codes.Orchester))).status,200);
});

test('old pair replies without invitation expiry keep the in-memory-only behavior',async()=>{
  resetState();
  const first=await freshPairing();
  first.consumePairing('Orchester',codes.Orchester,undefined);
  assert.equal((await panelWith(first,desktop('/pairing/state'),fixed(codes.Orchester))).body.used,true);
  assert.equal((await panelWith(first,desktop('/pairing/show'),fixed(codes.Orchester))).status,410);
  assert.equal(existsSync(stateFile),false);
  const restarted=await freshPairing();
  assert.equal((await panelWith(restarted,desktop('/pairing/show'),fixed(codes.Orchester))).status,200);
  assert.equal((await panelWith(restarted,desktop('/pairing/state'),fixed(codes.Orchester))).body.used,false);
});

test('unreadable state counts as unused and is left untouched',async()=>{
  resetState();
  mkdirSync(laneStateDir,{recursive:true,mode:0o700});
  writeFileSync(stateFile,'not-json');
  const restarted=await freshPairing();
  assert.equal((await panelWith(restarted,desktop('/pairing/state'),fixed(codes.Orchester))).body.used,false);
  assert.equal((await panelWith(restarted,desktop('/pairing/show'),fixed(codes.Orchester))).status,200);
  assert.equal(readFileSync(stateFile,'utf8'),'not-json');
});

test('state write failures never crash or remove existing state',async()=>{
  resetState();
  mkdirSync(stateFile,{recursive:true});
  writeFileSync(join(stateFile,'keep'),'x');
  const module=await freshPairing();
  assert.doesNotThrow(()=>module.consumePairing('Orchester',codes.Orchester,EXP));
  assert.equal((await panelWith(module,desktop('/pairing/state'),fixed(codes.Orchester))).body.used,true);
  assert.equal(existsSync(join(stateFile,'keep')),true);
});

test('gateway records only 2xx pair replies carrying the invitation expiry',async()=>{
  const http=await import('node:http');
  const {routes,forward}=await import('./gateway.mjs');
  resetState();
  let reply={status:200,body:{token:'t',device_id:'d',expires_at:EXP/1000+86400*30,invitation_expires_at:EXP/1000}};
  let seen, finishPair=null;
  const backend=http.createServer((req,res)=>{
    let body='';req.on('data',part=>body+=part);
    req.on('end',()=>{
      if(req.method==='GET' && req.url==='/remote/v1/info'){res.writeHead(403);res.end();return}
      if(req.method==='POST' && req.url==='/remote/v1/pair'){
        seen=JSON.parse(body);
        res.writeHead(reply.status,{'content-type':'application/json'});
        if(reply.headersOnly){
          res.flushHeaders();
          finishPair=new Promise(resolve=>res.on('finish',resolve));
          setTimeout(()=>res.end(JSON.stringify(reply.body)),80);
        }else res.end(JSON.stringify(reply.body));
        return;
      }
      res.writeHead(404);res.end();
    });
  });
  await new Promise(resolve=>backend.listen(0,'127.0.0.1',resolve));
  const previous=routes.Orchester.target;
  routes.Orchester.target=backend.address().port;
  const loop=[{address:'127.0.0.1',mask:'255.255.255.0'}];
  const gateway=http.createServer((req,res)=>forward(req,res,'Orchester',loop));
  await new Promise(resolve=>gateway.listen(0,'127.0.0.1',resolve));
  const port=gateway.address().port;
  const call=(path,method,payload,headers={})=>new Promise((resolve,reject)=>{
    const body=payload===undefined?undefined:Buffer.from(payload);
    const request=http.request({hostname:'127.0.0.1',port,path,method,
      headers:{host:'127.0.0.1:7337',...(body?{'content-length':body.length,'content-type':'application/json'}:{}),...headers}},res=>{
      let text='';res.setEncoding('utf8');
      res.on('data',part=>text+=part).on('end',()=>resolve({status:res.statusCode,body:text?JSON.parse(text):null}));
    });
    request.on('error',reject);request.end(body);
  });
  const pause=()=>new Promise(resolve=>setTimeout(resolve,30));
  try{
    let state;
    for(let i=0;i<100;i++){
      state=await call('/pairing/state','POST',undefined,{'x-orchester-desktop':'pairing-v1','content-length':0});
      if(state.body?.online)break;
      await new Promise(resolve=>setTimeout(resolve,20));
    }
    assert.equal(state.body?.online,true);
    const payload=JSON.stringify({code:codes.Orchester,device_name:'Phone'});
    const paired=await call('/remote/v1/pair','POST',payload);
    assert.equal(paired.status,200);
    assert.equal(seen.code,codes.Orchester);
    await pause();
    assert.deepEqual(JSON.parse(readFileSync(stateFile,'utf8')),{version:1,used:{[digestOf('Orchester',codes.Orchester,EXP)]:'Orchester'}});
    const restarted=await freshPairing();
    const blocked=await panelWith(restarted,desktop('/pairing/show'),fixed(codes.Orchester));
    assert.equal(blocked.status,410);
    assert.deepEqual(blocked.body,{error:'used'});

    resetState();
    reply={status:200,body:{token:'t',device_id:'d',expires_at:EXP/1000}};
    const rotated=await call('/remote/v1/pair','POST',JSON.stringify({code:NEW_CODE,device_name:'Phone'}));
    assert.equal(rotated.status,200);
    await pause();
    assert.equal(existsSync(stateFile),false);
    const afterRotate=await freshPairing();
    assert.equal((await panelWith(afterRotate,desktop('/pairing/show'),fixed(NEW_CODE,EXP))).status,200);

    resetState();
    reply={status:401,body:{error:'invalid'}};
    assert.equal((await call('/remote/v1/pair','POST',payload)).status,401);
    await pause();
    assert.equal(existsSync(stateFile),false);

    resetState();
    reply={status:200,body:{token:'t',device_id:'d'}};
    assert.equal((await call('/remote/v1/pair','POST',payload)).status,200);
    await pause();
    assert.equal(existsSync(stateFile),false);
    const compat=await freshPairing();
    assert.equal((await panelWith(compat,desktop('/pairing/show'),fixed(codes.Orchester))).status,200);

    resetState();
    // The last shown invitation is persisted synchronously before the 2xx
    // reply is piped; dropping the phone after headers cannot lose it.
    let shownStatus;
    const shownResponse={writeHead(value){shownStatus=value},end(){}};
    await servePanel(desktop('/pairing/renew'),shownResponse,'Orchester',[{address:IP,wifi:true}],true,async()=>({code:NEW_CODE,expiresAt:EXP}));
    assert.equal(shownStatus,200);
    reply={status:200,headersOnly:true,body:{token:'t',device_id:'d',expires_at:EXP/1000+86400*30}};
    await new Promise((resolve,reject)=>{
      const body=Buffer.from(JSON.stringify({code:NEW_CODE,device_name:'Phone'}));
      const request=http.request({hostname:'127.0.0.1',port,path:'/remote/v1/pair',method:'POST',
        headers:{host:'127.0.0.1:7337','content-length':body.length,'content-type':'application/json'}},res=>{
        try{
          const expected={version:1,used:{[digestOf('Orchester',NEW_CODE,EXP)]:'Orchester'}};
          assert.deepEqual(JSON.parse(readFileSync(stateFile,'utf8')),expected);
        }catch(error){reject(error);return}
        res.destroy();
        resolve();
      });
      request.on('error',()=>{});
      request.end(body);
    });
    await Promise.race([finishPair,new Promise((_,reject)=>setTimeout(()=>reject(Error('reply was not drained')),1000))]);
    await pause();
    assert.deepEqual(JSON.parse(readFileSync(stateFile,'utf8')),{version:1,used:{[digestOf('Orchester',NEW_CODE,EXP)]:'Orchester'}});
    const restartedShown=await freshPairing();
    const blockedShown=await panelWith(restartedShown,desktop('/pairing/show'),fixed(NEW_CODE,EXP));
    assert.equal(blockedShown.status,410);
    assert.deepEqual(blockedShown.body,{error:'used'});
  }finally{
    routes.Orchester.target=previous;
    gateway.closeAllConnections();backend.closeAllConnections();
    await new Promise(resolve=>gateway.close(resolve));
    await new Promise(resolve=>backend.close(resolve));
  }
});
