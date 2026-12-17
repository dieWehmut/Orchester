// Dedicated LAN entry point for the four authenticated mobile services.
// No desktop administration, pairing management, provider or model ports.
import { servePanel,consumePairing,consumeShownPairing } from './pairing.mjs';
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
      result.push({address:n.address,mask:n.netmask,wifi:/wlan|wi[ -]?fi|wireless|无线/i.test(name)});
    }
  }
  if(!result.length) throw Error('Connect to a trusted private LAN first.');
  return result.sort((a,b)=>Number(b.wifi)-Number(a.wifi));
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
function guard(req,app,links) {
  const spec=routes[app];
  const {remoteAddress,localAddress}=req.socket;
  if (!allowed(remoteAddress,links)) return 403;
  if (!links.some(n=>n.address===localAddress) && localAddress!=='127.0.0.1') return 403;
  if (req.headers.host!==localAddress+':'+spec.port) return 403;
  if(req.headers.origin && !['https://localhost','capacitor://localhost','http://localhost'].includes(req.headers.origin))return 403;
  return 0;
}
export function accept(req,app,links,upgrade) {
  const spec=routes[app];
  const denied=guard(req,app,links);
  if(denied)return denied;
  if(!['GET','POST','DELETE'].includes(req.method) || !req.url.startsWith(spec.prefix) ||
    req.url.includes('\\') || req.url.includes('#') || /(?:^|\/)(?:\.|%2e){1,2}(?:\/|$)/i.test(req.url.split('?')[0])) return 404;
  if(upgrade && (app!=='Orchester' || req.method!=='GET' || req.headers.upgrade?.toLowerCase()!=='websocket' ||
     !/^\/remote\/v1\/terminals\/[a-zA-Z0-9_-]+\/ws(?:\?|$)/.test(req.url))) return 403;
  if (req.url.split('?')[0]===spec.prefix+'pair' && !permitted(app+':'+req.socket.remoteAddress,8)) return 429;
  return 0;
}
// Public connection status page on GET/HEAD / only. Same peer, bind address,
// Host and Origin checks as the API; every other path keeps the old rules.
export function status(req,app,links) {
  const url=req.url;
  if(!['GET','HEAD'].includes(req.method) || typeof url!=='string' || (url!=='/' && !url.startsWith('/?')))return 404;
  return guard(req,app,links);
}
// Only fixed app names, validated IPv4 literals and fixed ports are
// interpolated, so no request-controlled text reaches the markup. The page
// never shows pairing codes, tokens, hostnames, paths or internal ports.
export function statusPage(app,address,up,loopback) {
  const url='http://'+address+':'+routes[app].port;
  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark">
<title>${app} · 连接状态</title>
<style>
*{box-sizing:border-box}
body{margin:0;padding:24px 16px;display:flex;justify-content:center;background:#f4f5f7;color:#1f2328;font:16px/1.7 system-ui,-apple-system,"Segoe UI",Roboto,"Noto Sans SC","PingFang SC","Microsoft YaHei",sans-serif}
main{width:100%;max-width:34rem}
section{background:#fff;border:1px solid #e4e7eb;border-radius:16px;padding:18px 20px;margin-bottom:12px}
h1{margin:0;font-size:1.3rem}
h2{margin:0 0 8px;font-size:.9rem;font-weight:600;color:#57606a}
p{margin:6px 0}
ol{margin:6px 0;padding-left:1.4em}
li{margin:4px 0}
.muted{color:#57606a;font-size:.92rem}
.state{display:flex;align-items:center;gap:8px;margin-top:10px;font-weight:600}
.dot{width:10px;height:10px;border-radius:50%;background:${up?'#1a7f37':'#d4a72c'}}
code{display:block;padding:10px 12px;border-radius:10px;background:#f0f2f5;word-break:break-all;font-size:.95rem}
.btn{display:block;margin-top:10px;padding:12px 16px;border-radius:12px;background:#2563eb;color:#fff;font-weight:600;text-align:center;text-decoration:none}
.pair{display:inline-block;margin-top:8px;color:#2563eb}
@media (prefers-color-scheme:dark){body{background:#0f1114;color:#e6e8eb}section{background:#191d22;border-color:#2b3138}h2,.muted{color:#9aa4b0}code{background:#22272e}.btn{background:#3b82f6}.pair{color:#7fb0ff}}
</style>
</head>
<body>
<main>
<section>
<h1>${app}</h1>
<p class="muted">手机连接状态页</p>
<p class="state"><span class="dot"></span>${up?'服务在线':'服务未开启'}</p>
${up?'':'<p class="muted">请先在电脑上启动该服务，然后刷新本页。</p>'}
</section>
<section>
<h2>连接地址</h2>
<code>${url}</code>
</section>
<section>
<h2>手机如何发现</h2>
<ol>
<li>手机与电脑连接同一 Wi-Fi。</li>
<li>打开 ${app} 的「连接电脑」页，稍候列表会出现这台电脑，点选即可连接。</li>
<li>列表里没有时，在地址框手动输入上面的地址。使用 Tailscale 跨网段时同样这样填写。</li>
</ol>
</section>
<section>
<h2>下载应用</h2>
<p class="muted">在 GitHub Releases 选择标题带 Android 的正式版 APK。</p>
<a class="btn" href="https://github.com/dieWehmut/${app}/releases" target="_blank" rel="noreferrer">下载 ${app} Android APK</a>
</section>
<section>
<p class="muted">新手机首次连接需要配对，未配对的设备无法访问电脑上的任何内容。请在应用内发起配对，并按电脑上的提示确认。</p>
${loopback?'<a class="pair" href="/pairing">打开本机配对页</a><span class="muted">（仅电脑本机可见）</span>':''}
</section>
</main>
</body>
</html>
`;
}
function capture(limit) {
  const chunks=[];let size=0,overflow=false;
  return {
    push(chunk){
      if(overflow)return;
      if(size+chunk.length>limit){overflow=true;chunks.length=0;return}
      size+=chunk.length;chunks.push(chunk);
    },
    text(){return overflow?'':Buffer.concat(chunks).toString('utf8')},
  };
}
export function forward(req,session,app,links,head) {
  const spec=routes[app], ws=head!==undefined;
  const fail=code=>{
    if(ws)session.end('HTTP/1.1 '+code+' Rejected\r\nConnection: close\r\n\r\n');
    else if(session.headersSent)session.destroy();
    else session.writeHead(code,{'Cache-Control':'no-store',Connection:'close'}).end();
  };
  if(!ws && (req.url==='/pairing'||req.url.startsWith('/pairing?')||req.url.startsWith('/pairing/'))) {
    return servePanel(req,session,app,links,online.has(app)).catch(()=>fail(500)).finally(()=>refresh(app));
  }
  if(!ws && status(req,app,links)===0) {
    const body=statusPage(app,req.socket.localAddress,online.has(app),req.socket.remoteAddress==='127.0.0.1');
    session.writeHead(200,{
      'Content-Type':'text/html; charset=utf-8',
      'Content-Length':Buffer.byteLength(body),
      'Cache-Control':'no-store',
      'X-Content-Type-Options':'nosniff',
      'Referrer-Policy':'no-referrer',
      'Content-Security-Policy':"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    });
    return session.end(req.method==='HEAD'?undefined:body);
  }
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
  const pairing=req.method==='POST' && req.url.split('?')[0]===spec.prefix+'pair';
  const pairRequest=pairing?capture(4096):null;
  if(pairing)req.on('data',chunk=>pairRequest.push(chunk));
  let connected=false, replyStream=null;
  const pipe=request({hostname:'127.0.0.1',port:spec.target,path:req.url,method:req.method,headers,
     agent:false,timeout:90000},res=>{
    if(ws){res.resume();return fail(502)}
    const replyPair=pairing && res.statusCode>=200 && res.statusCode<300;
    if(replyPair){
      let code;
      try{code=JSON.parse(pairRequest.text())?.code}catch{}
      consumeShownPairing(app,code);
    }
    const replyBody=replyPair?capture(65536):null;
    if(replyBody){
      res.on('data',chunk=>replyBody.push(chunk));
      let recorded=false;
      const remember=()=>{
        if(recorded)return;recorded=true;
        let code,info;
        try{code=JSON.parse(pairRequest.text())?.code}catch{}
        try{info=JSON.parse(replyBody.text())}catch{}
        if(info?.invitation_expires_at!=null)consumePairing(app,code,info.invitation_expires_at);
      };
      res.on('end',remember);res.on('close',remember);
    }
    replyStream=res;
    const reply={'cache-control':'no-store','x-content-type-options':'nosniff'};
    for(const h of ['content-length','content-type','retry-after','content-encoding']) if(res.headers[h])reply[h]=res.headers[h];
    session.writeHead(res.statusCode,reply);
    res.on('error',()=>session.destroy());
    res.pipe(session);
  });
  pipe.on('timeout',()=>pipe.destroy()).on('error',()=>{if(!connected)fail(502)});
  req.on('error',()=>pipe.destroy());
  const detach=()=>{
    if(connected)return;
    if(pairing && replyStream){
      // A phone may disconnect right after receiving headers. Keep draining
      // the backend pairing reply so a completed handshake is still observed.
      replyStream.unpipe(session);replyStream.resume();
    }else{
      if(replyStream)replyStream.destroy();
      pipe.destroy();
    }
  };
  session.on('error',()=>{if(connected)pipe.destroy();else detach();}).on('close',detach);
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
