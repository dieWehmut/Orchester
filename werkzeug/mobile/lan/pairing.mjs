// Local desktop settings surface. Keep credentials off the unauthenticated LAN routes.
import { execFile } from 'node:child_process';
import { chmodSync, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import { isIPv4 } from 'node:net';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { createHash, randomBytes } from 'node:crypto';
import qrcode from 'qrcode-generator';

const ports = new Map(Object.entries({Orchester:7337, Entwurf:48124, Sandkasten:18082, Selbstlauf:48921}));
const secrets = new Map(), used = new Set(), records = new Map(), shown = new Map(), pending = new Set();
const template = readFileSync(new URL('pairing.html', import.meta.url), 'utf8');

// Used invitations survive gateway restarts as SHA-256 digests of
// (app, code, invitation expiry). The raw pairing code is never persisted.
function usedStateFile() {
  const base = process.env.XDG_STATE_HOME
    ? join(process.env.XDG_STATE_HOME, 'orchester-lan')
    : process.platform === 'win32' && process.env.LOCALAPPDATA
      ? join(process.env.LOCALAPPDATA, 'Orchester-LAN')
      : join(homedir(), '.local', 'state', 'orchester-lan');
  return join(base, 'pairing-used.json');
}
function normalizeExpiry(value) {
  const n = typeof value === 'number' ? value
    : typeof value === 'string' && /^\d+$/.test(value.trim()) ? Number(value.trim()) : NaN;
  if (!Number.isSafeInteger(n) || n <= 0) return;
  return n < 100000000000 ? n * 1000 : n;
}
function invitationDigest(app, code, expiresAt) {
  const expiry = normalizeExpiry(expiresAt);
  if (!ports.has(app) || typeof code !== 'string' || !expiry) return;
  const normalized = code.trim().toLowerCase();
  if (!normalized || normalized.length > 128) return;
  return createHash('sha256').update(app + '\0' + normalized + '\0' + expiry).digest('hex');
}
function loadUsedRecords() {
  records.clear();
  try {
    const parsed = JSON.parse(readFileSync(usedStateFile(), 'utf8'));
    const entries = parsed && typeof parsed === 'object' && parsed.used &&
      typeof parsed.used === 'object' && !Array.isArray(parsed.used) ? parsed.used : {};
    for (const [digest, app] of Object.entries(entries))
      if (/^[0-9a-f]{64}$/.test(digest) && ports.has(app) && app !== 'Sandkasten') records.set(app, digest);
  } catch { /* Missing or unreadable state counts as unused and stays untouched. */ }
}
function saveUsedRecords() {
  let temp;
  try {
    const file = usedStateFile(), dir = dirname(file);
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    try { chmodSync(dir, 0o700); } catch {}
    temp = join(dir, '.pairing-used.' + process.pid + '.' + randomBytes(6).toString('hex') + '.tmp');
    const body = JSON.stringify({ version: 1, used: Object.fromEntries([...records].map(([app, digest]) => [digest, app])) }) + '\n';
    writeFileSync(temp, body, { encoding: 'utf8', mode: 0o600, flag: 'wx' });
    try { chmodSync(temp, 0o600); } catch {}
    renameSync(temp, file);
    temp = undefined;
  } catch { /* Any failure keeps the previous state file and leaves pairing in memory. */ }
  finally { if (temp) try { unlinkSync(temp); } catch {} }
}
loadUsedRecords();

export function localPanel(req, app) {
  return ports.has(app) && req.socket.remoteAddress === '127.0.0.1' &&
    req.socket.localAddress === '127.0.0.1' && req.headers.host === '127.0.0.1:' + ports.get(app);
}
function privateIp(ip) {
  return typeof ip === 'string' && isIPv4(ip) &&
    /^(?:10\.|192\.168\.|172\.(?:1[6-9]|2\d|3[01])\.)/.test(ip);
}
export function buildPayload(app,ip,code,expiresAt,now=Date.now()) {
  const rule=app==='Orchester' ? /^[0-9a-f]{12}$/ : app==='Sandkasten' ? /^[0-9a-f]{64}$/ : /^\d{6}$/;
  if(!ports.has(app) || typeof code!=='string' || !rule.test(code) ||
     !Number.isSafeInteger(expiresAt) || expiresAt<=now || expiresAt>now+600000 || !privateIp(ip))
    throw Error('invalid pairing data');
  return {v:1,app,address:'http://'+ip+':'+ports.get(app),code,expiresAt};
}
function issue(app) {
  const now=Date.now();
  for (const [key,entry] of secrets) if (entry.until<now) secrets.delete(key);
  if(secrets.size>=256) secrets.delete(secrets.keys().next().value);
  const key=randomBytes(24).toString('hex');
  secrets.set(key,{app,until:now+3600000});
  return key;
}
function worker(app,renew) {
  return new Promise((resolve,reject)=>{
    const failed=()=>reject(Error('desktop service unavailable'));
    if(process.platform!=='win32'||!process.env.SystemRoot || !ports.has(app))return failed();
    const exe=join(process.env.SystemRoot,'System32','wsl.exe');
    const child=execFile(exe,['-d',process.env.ORCHESTER_LAN_DISTRO || 'Ubuntu-22.04',
      '--cd','~','--exec','bash','project/Orchester/werkzeug/mobile/lan/hosts.sh',renew?'renew':'panel',app],
      {windowsHide:true,timeout:45000,maxBuffer:4096,encoding:'utf8'},(err,out)=>{
        if(err)return failed();
        try{resolve(JSON.parse(out))}catch{failed()}
      });
    child.stdin.on('error',failed);
    child.stdin.end('orchester-local-panel-v1\n');
  });
}
export function consumePairing(app, code, expiresAt) {
  if (!ports.has(app) || app === 'Sandkasten') return;
  used.add(app);
  const digest = invitationDigest(app, code, expiresAt);
  if (!digest) return;
  records.set(app, digest);
  saveUsedRecords();
}
// Persist the digest of the invitation most recently shown to the user.
// Called synchronously as soon as a 2xx pair reply starts, so losing the
// reply body cannot make a restarted gateway serve the same code again.
export function consumeShownPairing(app, code) {
  if (!ports.has(app) || app === 'Sandkasten') return;
  used.add(app);
  const last = shown.get(app);
  if (!last) return;
  if (typeof code === 'string' && code.trim().toLowerCase() !== last.code) return;
  shown.delete(app);
  const digest = invitationDigest(app, last.code, last.expiresAt);
  if (!digest) return;
  records.set(app, digest);
  saveUsedRecords();
}
export function nativePanel(req) {
  // Browsers cannot send this header cross-origin without preflight.
  // Browser traffic, including same-site frames, must use a panel session.
  return req.headers['x-orchester-desktop'] === 'pairing-v1' &&
    req.headers.origin === undefined && req.headers['sec-fetch-site'] === undefined;
}
export async function servePanel(req,res,app,links,online,readPanel=worker) {
  const reply=(status,data,html=false)=>{
    const type=html?'text/html':'application/json';
    res.writeHead(status,{
      'Content-Type':type+'; charset=utf-8', 'X-Content-Type-Options':'nosniff',
      'Cache-Control':'no-store','Referrer-Policy':'no-referrer',
      'Content-Security-Policy':"default-src 'none'; script-src 'nonce-"+nonce+"'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'self' http://tauri.localhost https://tauri.localhost tauri://localhost http://127.0.0.1:* file:; object-src 'none'; form-action 'none'; base-uri 'none'",
    });
    res.end(html?data:JSON.stringify(data));
  };
  const nonce=randomBytes(18).toString('hex');
  if(!localPanel(req,app))return reply(404,{});
  // A non-embedded top-level page or a local application frame can bootstrap.
  // No Access-Control-Allow-Origin header. No secret is delivered on GET.
  const ips=links.map(n=>n.address).filter(privateIp);
  if(req.method==='GET' && ['/pairing','/pairing?embed=1'].includes(req.url)){
    const init={app,port:ports.get(app),ips,wifi:links.filter(n=>n.wifi).map(n=>n.address).filter(privateIp),online,token:issue(app),embed:req.url.endsWith('?embed=1')};
    return reply(200,template.replaceAll('__NONCE__',nonce).replace('__INIT__',JSON.stringify(init)),true);
  }
  const native=nativePanel(req);
  const key=secrets.get(req.headers['x-pairing-session']);
  const browser=key && key.app===app && key.until>=Date.now() &&
    req.headers.origin==='http://'+req.headers.host &&
    (!req.headers['sec-fetch-site'] || req.headers['sec-fetch-site']==='same-origin');
  if(req.method!=='POST' || (!native && !browser) ||
      req.headers['transfer-encoding'] || Number(req.headers['content-length']||0)!==0)return reply(403,{});
  if (req.url==='/pairing/version') {
    try{
      const {checkDesktop}=await import('./versions.mjs');
      return reply(200,await checkDesktop(app));
    }catch(error){return reply(503,{error:error.message==='no_release'?'no_release':'offline'})}
  }
  if(req.url==='/pairing/state')return reply(200,{online,used:used.has(app)||records.has(app),...(native?{
    app,port:ports.get(app),ips,wifi:links.filter(n=>n.wifi && ips.includes(n.address)).map(n=>n.address),
  }:{})});
  if(!['/pairing/show','/pairing/renew'].includes(req.url))return reply(404,{});
  const renew=req.url==='/pairing/renew';
  const ip=req.headers['x-pairing-address'];
  if(!ips.includes(ip) || (renew && app==='Sandkasten'))return reply(400,{});
  if(pending.has(app))return reply(409,{error:'busy'});
  if(!renew && used.has(app))return reply(410,{error:'used'});
  try{
    pending.add(app);
    shown.delete(app);
    const info=await readPanel(app,renew);
    if(app==='Entwurf' && info.restartRequired===true)return reply(409,{error:'legacy_host'});
    if(info.used)return reply(410,{error:'used'});
    if(info.closed)return reply(410,{error:'closed'});
    const now=Date.now();
    if(info.expired||info.expiresAt<=now)return reply(410,{error:'expired'});
    const payload=buildPayload(app,ip,info.code,info.expiresAt,now);
    if(!renew && records.has(app)) {
      if(records.get(app)===invitationDigest(app,payload.code,payload.expiresAt))return reply(410,{error:'used'});
      records.delete(app);saveUsedRecords();
    }
    const qr=qrcode(0,'M');
    qr.addData(JSON.stringify(payload),'Byte');qr.make();
    const n=qr.getModuleCount(),cells=[];
    for(let i=0;i<n;i++)for(let j=0;j<n;j++)if(qr.isDark(i,j))cells.push(i*n+j);
    if(renew){used.delete(app);if(records.delete(app))saveUsedRecords();}
    shown.set(app,{code:payload.code,expiresAt:payload.expiresAt});
    return reply(200,{code:payload.code,expiresAt:payload.expiresAt,n,cells});
  }catch{return reply(503,{error:'offline'})}
  finally{pending.delete(app)}
}
