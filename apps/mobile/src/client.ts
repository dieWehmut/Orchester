import { Capacitor, CapacitorHttp } from '@capacitor/core'
export type Project = { id: string; name: string; path: string }
export type FolderEntry = { name: string; path: string; type: 'directory' | 'file' }
export type FolderPage = { path: string; parent_path: string | null; roots: string[]; entries: FolderEntry[]; next_offset: number | null }
export type Run = { project_id?: string; workspace?: string; created_at?: number; id: string; agent: string; prompt: string; state: string; session_id?: string | null; error_code?: string | null }
export type Events = { events: { seq: number; event: unknown }[]; next_cursor: number; state: string }
// Cleartext HTTP is only acceptable on the local network or a private overlay
// (RFC1918, Tailscale CGNAT, loopback, emulator host and local-only names).
function isPrivateHost(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/\.$/, '')
  if (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host.endsWith('.local') ||
    host.endsWith('.ts.net')
  ) return true
  if (host.startsWith('[') && host.endsWith(']')) {
    const ipv6 = host.slice(1, -1)
    if (ipv6 === '::1' || ipv6 === '0:0:0:0:0:0:0:1') return true
    const first = ipv6.startsWith('::') ? 0 : parseInt(ipv6.split(':')[0] || '0', 16)
    // fc00::/7 unique local and fe80::/10 link-local.
    return (first & 0xfe00) === 0xfc00 || (first & 0xffc0) === 0xfe80
  }
  const parts = host.split('.')
  if (parts.length !== 4 || parts.some((part) => !/^\d{1,3}$/.test(part))) return false
  const octets = parts.map(Number)
  if (octets.some((octet) => octet > 255)) return false
  const [a, b] = octets as [number, number, number, number]
  return (
    a === 10 ||
    a === 127 ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 100 && b >= 64 && b <= 127)
  )
}
export function normalizeAddress(input: string): string {
  const value = input.trim()
  const url = new URL(value.includes('://') ? value : `http://${value}`)
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password || url.search || url.hash || url.pathname !== '/') throw new Error('请输入电脑 IP、主机名或完整 HTTP(S) 地址，不要包含路径或凭据')
  if (url.protocol === 'http:' && !isPrivateHost(url.hostname)) throw new Error('连接局域网以外的电脑必须使用 https:// 地址')
  // URL removes the default :80 port. Preserve that explicit choice rather
  // than silently connecting to Orchester's default on a different port.
  const explicitPort = /^(?:\[[^\]]+\]|[^:/?#]+):\d+\/?$/.test(value)
  if (!url.port && !value.includes('://') && !explicitPort) url.port = '7337'
  return url.origin
}
export class RemoteError extends Error { constructor(readonly status: number, message: string) { super(message) } }

// AbortSignal.timeout only exists from Chromium 103; the stock Android 11
// WebView ships Chromium 83, so build an equivalent controller by hand.
function timeoutSignal(ms: number): { signal: AbortSignal; clear: () => void } {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), ms)
  return { signal: controller.signal, clear: () => clearTimeout(timer) }
}
export class RemoteClient {
  constructor(readonly address: string, private token = '') {}
  async request<T>(path: string, method = 'GET', data?: unknown): Promise<T> {
    const headers: Record<string,string> = { 'Content-Type': 'application/json' }
    if (this.token) headers.Authorization = `Bearer ${this.token}`
    const url = `${this.address}/remote/v1${path}`
    let status: number, body: unknown
    if (Capacitor.isNativePlatform()) {
      const response = await CapacitorHttp.request({ url, method, headers, data, responseType:'json', connectTimeout:10000, readTimeout:20000, disableRedirects:true })
      status = response.status; body = response.data
    } else {
      const timeout = timeoutSignal(20000)
      try {
        const response = await fetch(url, { method, headers, ...(data === undefined ? {} : { body: JSON.stringify(data) }), signal: timeout.signal, redirect:'error', credentials:'omit' })
        status = response.status; const raw = await response.text(); try { body = raw ? JSON.parse(raw) : undefined } catch { body = raw }
      } finally {
        timeout.clear()
      }
    }
    if (status < 200 || status >= 300) {
      let message = `请求失败 (${status})，请检查电脑服务和配对码`
      if (status === 401) message = path === '/pair' ? '配对码不正确或已失效，请在电脑生成新配对码' : '配对已过期，请输入新配对码重新配对'
      if (status === 409) message = '项目目录或任务状态已改变，请刷新后重试'
      if (status === 403 && path.startsWith('/folders')) message = '此目录不在电脑允许浏览的范围内，或没有访问权限'
      if (status === 413 && path.startsWith('/folders')) message = '此目录项过多，请输入更具体的子目录路径'
      if (status === 404 && (path.startsWith('/folders') || path.startsWith('/projects'))) message = '目录或项目不存在；请检查路径和电脑版服务版本'
      if (status === 429) message = path === '/pair'
        ? '暂时无法配对，请在电脑生成新配对码；仍失败时检查已配对设备数量'
        : '任务数量达到上限，请停止运行中的任务或删除已结束的记录后重试'
      if (status === 404 && path.startsWith('/runs/')) message = '任务不存在或已被其他设备删除，请刷新任务记录'
      if (path.startsWith('/terminals')) {
        if (status === 404) message = '终端已过期或被关闭，请新建一个终端'
        if (status === 409) message = '终端正在被其他连接使用，请稍后重连'
        if (status === 429) message = '已达到终端数量上限，请关闭不需要的终端'
      }
      throw new RemoteError(status, message)
    }
    if (status !== 204 && typeof body === 'string') throw new Error('电脑返回了无法识别的响应，请检查地址和服务端口')
    return body as T
  }
  async pair(code: string, deviceName: string) {
    const result = await this.request<{token:string; device_id:string; expires_at:number}>('/pair','POST',{code,device_name:deviceName})
    this.token = result.token
    return result
  }
}

export function newIdempotencyKey(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, '0')).join('')
}
