// Public desktop update checks for the four companion apps. No credentials.
import { execFile } from 'node:child_process';

// Versions this machine publishes next. Windows file versions may override these.
export const installed = { Orchester:'0.1.14', Entwurf:'0.1.2', Sandkasten:'0.1.1', Selbstlauf:'0.9.6' };
const LIMIT = 1024*1024, TIMEOUT = 5000, TTL = 300000;
const SEMVER = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-((?:0|[1-9][0-9]*|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*))*))?$/;

export function parse(version) {
  const match = typeof version==='string' && version.match(SEMVER);
  if (!match) return;
  return { core:match.slice(1,4).map(Number), pre:match[4] ? match[4].split('.') : [] };
}

// Semver precedence. Pre-releases rank below their release, identifiers compare per semver 11.
export function compare(a,b) {
  const x=parse(a), y=parse(b);
  if (!x || !y) throw Error('bad_version');
  for (let i=0;i<3;i++) if (x.core[i]!==y.core[i]) return x.core[i]<y.core[i]?-1:1;
  if (!x.pre.length || !y.pre.length) return x.pre.length===y.pre.length?0:(x.pre.length?-1:1);
  for (let i=0;i<Math.min(x.pre.length,y.pre.length);i++) {
    const p=x.pre[i], q=y.pre[i], pn=/^[0-9]+$/.test(p), qn=/^[0-9]+$/.test(q);
    if (p===q) continue;
    if (pn && qn) return Number(p)<Number(q)?-1:1;
    if (pn!==qn) return pn?-1:1;
    return p<q?-1:1;
  }
  return x.pre.length===y.pre.length?0:(x.pre.length<y.pre.length?-1:1);
}

// Only canonical release pages of the owning repository. Asset and API links are rejected.
function safeUrl(repo,url) {
  const expected = 'https://github.com/dieWehmut/'+repo+'/releases/tag/';
  if (typeof url!=='string' || !url.startsWith(expected)) return false;
  const rest = url.slice(expected.length);
  if (!rest.length || /[\/\\?#]/.test(rest)) return false;
  try { return new URL(url).href===url; } catch { return false; }
}

export function select(repo,releases) {
  let best;
  if (!Array.isArray(releases)) return;
  for (const release of releases) {
    if (!release || typeof release!=='object' || release.draft!==false || release.prerelease!==false) continue;
    const tag = typeof release.tag_name==='string' ? release.tag_name : '';
    if (!tag.startsWith('desktop-v') || tag.toLowerCase().includes('android')) continue;
    const version = tag.slice('desktop-v'.length);
    if (!parse(version) || !safeUrl(repo,release.html_url)) continue;
    if (!best || compare(version,best.version)>0) {
      best = { version, url:release.html_url,
        published:typeof release.published_at==='string' ? release.published_at : '' };
    }
  }
  return best;
}

async function listing(repo, fetchImpl, signal) {
  const reply = await fetchImpl('https://api.github.com/repos/dieWehmut/'+repo+'/releases?per_page=100',
    { signal, headers:{ accept:'application/vnd.github+json', 'user-agent':'orchester-lan' }, redirect:'error' });
  if (!reply || reply.status!==200) throw Error('release_lookup_failed');
  const length = Number(reply.headers?.get?.('content-length') ?? 0);
  if (length>LIMIT) throw Error('response_too_large');
  let text;
  if (typeof reply.text==='function') {
    text = await reply.text();
    if (Buffer.byteLength(text)>LIMIT) throw Error('response_too_large');
  } else {
    const chunks=[]; let size=0;
    for await (const chunk of reply.body) {
      size += chunk.length;
      if (size>LIMIT) throw Error('response_too_large');
      chunks.push(chunk);
    }
    text = Buffer.concat(chunks).toString('utf8');
  }
  try { return JSON.parse(text); } catch { throw Error('bad_response'); }
}

// Trusted local override. Windows stamps the installed exe with its file version.
function fileVersion(app) {
  if (process.platform!=='win32' || !process.env.LOCALAPPDATA) return Promise.resolve();
  const base = process.env.LOCALAPPDATA;
  const exe = app==='Orchester' || app==='Entwurf' ? app.toLowerCase()+'-desktop.exe' : app+'.exe';
  return new Promise(resolve=>{
    execFile('powershell.exe',
      ['-NoProfile','-NonInteractive','-Command',
        'foreach($x in @($env:ORCHESTER_LAN_EXE1,$env:ORCHESTER_LAN_EXE2)){$v=(Get-Item -LiteralPath $x -ErrorAction SilentlyContinue).VersionInfo.ProductVersion; if($v){$v; break}}'],
      { timeout:TIMEOUT, windowsHide:true, env:{...process.env,
        ORCHESTER_LAN_EXE1:base+'\\'+app+'\\'+exe,
        ORCHESTER_LAN_EXE2:base+'\\Programs\\'+app+'\\'+exe} },
      (error,stdout)=>resolve(error ? undefined : String(stdout).trim().replace(/^(\d+\.\d+\.\d+)\.0$/,'$1')));
  });
}

export async function checkDesktop(app,options={}) {
  if (!Object.hasOwn(installed,app)) throw Error('unknown_app');
  const fetchImpl = options.fetch ?? globalThis.fetch;
  const detect = options.detect ?? fileVersion;
  const now = options.now ?? Date.now;
  const cache = options.cache ?? checkDesktop.cache;
  let current = installed[app];
  const detected = await detect(app);
  if (parse(detected)) current = detected;
  const hit = cache.get(app);
  let latest = hit && now()-hit.at<TTL ? hit.promise : undefined;
  if (!latest) {
    latest = (async()=>{
      const controller = new AbortController();
      const timer = setTimeout(()=>controller.abort(), options.timeout ?? TIMEOUT);
      try {
        const best = select(app, await listing(app,fetchImpl,controller.signal));
        if (!best) throw Error('no_release');
        return best;
      } finally { clearTimeout(timer); }
    })();
    cache.set(app,{at:now(),promise:latest});
    latest.catch(()=>{ if (cache.get(app)?.promise===latest) cache.delete(app); });
  }
  const best = await latest;
  return { current, latest:best.version, available:compare(best.version,current)>0,
    url:best.url, published:best.published };
}
checkDesktop.cache = new Map();
