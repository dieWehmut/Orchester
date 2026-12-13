// Dedicated LAN entry point for the four authenticated mobile services.
// No desktop administration, pairing management, provider or model ports.
import { createServer, request } from 'node:http';
import { networkInterfaces, hostname } from 'node:os';
import { isIPv4 } from 'node:net';
import { createSocket } from 'node:dgram';
import { pathToFileURL } from 'node:url';

export const routes = {
  Orchester: { port:7337, target:27337, prefix:'/remote/v1/', probe:'/remote/v1/info' },
  Entwurf: { port:48124, target:48125, prefix:'/v1/', probe:'/v1/projects' },
  Sandkasten: { port:18082, target:28082, prefix:'/v1/', probe:'/v1/runtimes' },
  Selbstlauf: { port:48921, target:48922, prefix:'/remote/v1/', probe:'/remote/v1/info' },
};
export const discoveryPort=48777;
function number(address) {
  return address.split('.').reduce((n,v)=>(n<<8)|Number(v),0);
}
export function local(address) {
  if (!isIPv4(address)) return false;
  const [a,b]=address.split('.').map(Number);
  return a===10 || (a===192 && b===168) || (a===172 && b>=16 && b<32) || (a===100 && b>=64 && b<128);
}
export function networks(requested) {
  const result=[];
  for(const [name,list] of Object.entries(networkInterfaces())) {
    if (/^vEthernet|VirtualBox|VMware/i.test(name)) continue;
    for (const n of list) {
      if (n.internal || !local(n.address) || (requested.length && !requested.includes(n.address))) continue;
      result.push({address:n.address,mask:n.netmask});
    }
  }
  if(!result.length) throw Error('Connect to a trusted private LAN first.');
  return result;
}
export function allowed(address,links) {
  if (address==='127.0.0.1') return true;
  if (!local(address)) return false;
  const [a,b]=address.split('.').map(Number);
  return (a===100 && b>=64 && b<=127) ||
    links.some(n=>((number(address)^number(n.address)) & number(n.mask))===0);
}
export function discovery(data,ready) {
  if(data.length>512) return;
  let query;
  try {query=JSON.parse(data.toString('utf8'))} catch {return}
  if (query?.service!=='orchester-lan' || query.version!==1 ||
      typeof query.app!=='string' || !Object.hasOwn(routes,query.app) ||
      typeof query.nonce!=='string' || !/^[0-9a-f]{32}$/.test(query.nonce) || !ready.has(query.app)) return;
  return Buffer.from(JSON.stringify({service:'orchester-lan',version:1,app:query.app,nonce:query.nonce,
    name:hostname().slice(0,80),port:routes[query.app].port}));
}
const rate=new Map();
function permitted(key,max) {
  const now=Date.now();
  let hit=rate.get(key);
  if (!hit || now>=hit.until) {
    if (rate.size>4096) for(const [k,h] of rate) if(now>=h.until)rate.delete(k);
    if (rate.size>4096) return false;
    hit={count:0,until:now+60000};
    rate.set(key,hit);
  }
  return ++hit.count<=max;
}
const online=new Set();
function refresh(app) {
  const route=routes[app];
  const req=request({hostname:'127.0.0.1',port:route.target,path:route.probe,method:'GET',
    agent:false,timeout:2000},reply=>{
    reply.resume();
    if(reply.statusCode===401 || reply.statusCode===403) online.add(app);
    else online.delete(app);
  });
  req.on('timeout',()=>req.destroy()).on('error',()=>online.delete(app)).end();
}
export function accept(req,app,links,upgrade) {
  const spec=routes[app];
  const {remoteAddress,localAddress}=req.socket;
  if (!allowed(remoteAddress,links)) return 403;
  if (!links.some(n=>n.address===localAddress) && localAddress!=='127.0.0.1') return 403;
  if (req.headers.host!==localAddress+':'+spec.port) return 403;
  if(req.headers.origin && !['https://localhost','capacitor://localhost','http://localhost'].includes(req.headers.origin))return 403;
  if(!['GET','POST','DELETE'].includes(req.method) || !req.url.startsWith(spec.prefix) ||
    req.url.includes('\\') || req.url.includes('#') || /(?:^|\/)(?:\.|%2e){1,2}(?:\/|$)/i.test(req.url.split('?')[0])) return 404;
  if(upgrade && (app!=='Orchester' || req.method!=='GET' || req.headers.upgrade?.toLowerCase()!=='websocket' ||
     !/^\/remote\/v1\/terminals\/[a-zA-Z0-9_-]+\/ws(?:\?|$)/.test(req.url))) return 403;
  if (req.url.split('?')[0]===spec.prefix+'pair' && !permitted(app+':'+remoteAddress,8)) return 429;
  return 0;
}
function forward(req,session,app,links,head) {
  const spec=routes[app], ws=head!==undefined;
  const fail=code=>{
    if(ws)session.end('HTTP/1.1 '+code+' Rejected\r\nConnection: close\r\n\r\n');
    else if(session.headersSent)session.destroy();
    else session.writeHead(code,{'Cache-Control':'no-store',Connection:'close'}).end();
  };
  const denied=accept(req,app,links,ws);
  if(denied)return fail(denied);
  if(!online.has(app))return fail(503);
  const headers={host:'127.0.0.1:'+spec.target};
  for(const name of ['content-type','content-length','authorization','accept','idempotency-key','x-idempotency-key']) {
    if(typeof req.headers[name]==='string')headers[name]=req.headers[name];
  }
  if(ws) {
    headers.connection='Upgrade';headers.upgrade='websocket';
    for(const name of ['sec-websocket-key','sec-websocket-version','sec-websocket-protocol','sec-websocket-extensions']){
      if(typeof req.headers[name]==='string')headers[name]=req.headers[name];
    }
  }
  let connected=false;
  const pipe=request({hostname:'127.0.0.1',port:spec.target,path:req.url,method:req.method,headers,
     agent:false,timeout:90000},res=>{
    if(ws){res.resume();return fail(502)}
    const reply={'cache-control':'no-store','x-content-type-options':'nosniff'};
    for(const h of ['content-length','content-type','retry-after','content-encoding']) if(res.headers[h])reply[h]=res.headers[h];
    session.writeHead(res.statusCode,reply);
    res.on('error',()=>session.destroy());
    res.pipe(session);
  });
  pipe.on('timeout',()=>pipe.destroy()).on('error',()=>{if(!connected)fail(502)});
  req.on('error',()=>pipe.destroy());
  session.on('error',()=>pipe.destroy()).on('close',()=>{if(!connected)pipe.destroy()});
  if(ws)pipe.on('upgrade',(response,peer,rest)=>{
    connected=true;
    const lines=['HTTP/1.1 101 Switching Protocols','Connection: Upgrade','Upgrade: websocket'];
    for(const h of ['sec-websocket-accept','sec-websocket-protocol','sec-websocket-extensions']){
      if(response.headers[h])lines.push(h+': '+response.headers[h]);
    }
    session.write(lines.join('\r\n')+'\r\n\r\n');
    if(head.length)peer.write(head);
    if(rest.length)session.write(rest);
    peer.setTimeout(0);session.setTimeout(0);
    peer.on('error',()=>session.destroy()).on('close',()=>session.destroy());
    session.on('close',()=>peer.destroy()).on('error',()=>peer.destroy());
    peer.pipe(session).pipe(peer);
  });
  if(ws)pipe.end();else req.pipe(pipe);
}
export function main(selected) {
  const links=networks(selected);
  const udp=createSocket('udp4');
  udp.on('message',(data,info)=>{
    if(!allowed(info.address,links) || !permitted('udp:'+info.address,100))return;
    const response=discovery(data,online);
    if(response)udp.send(response,info.port,info.address,()=>{});
  });
  udp.bind(discoveryPort,'0.0.0.0');
  const servers=[];
  for(const [app,spec] of Object.entries(routes)){
    refresh(app);
    const server=createServer({headersTimeout:12000,requestTimeout:45000,maxHeaderSize:16384},
      (req,res)=>forward(req,res,app,links));
    server.maxConnections=100;
    server.on('upgrade',(req,client,head)=>forward(req,client,app,links,head));
    server.on('connection',socket=>{
      if(!allowed(socket.remoteAddress,links))socket.destroy();
    });
    server.listen(spec.port,'0.0.0.0',()=>console.log(app,...links.map(n=>'http://'+n.address+':'+spec.port)));
    servers.push(server);
  }
  const timer=setInterval(()=>Object.keys(routes).forEach(refresh),5000);
  const stop=()=>{
    clearInterval(timer);
    udp.close();for(const s of servers){s.close();s.closeAllConnections()}
    setTimeout(()=>process.exit(0),1500).unref();
  };
  process.once('SIGINT',stop);process.once('SIGTERM',stop);
}
if(process.argv[1]&&pathToFileURL(process.argv[1]).href===import.meta.url)main(process.argv.slice(2));
