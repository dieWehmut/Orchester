import type { BootstrapDto, SessionBootstrapDto } from '@orchester/protokoll'
import { afterEach, describe, expect, it, vi } from 'vitest'

import type { HttpClient } from '../src/api/http'
import { createBootstrapStore } from '../src/stores/bootstrap'

const bootstrap: BootstrapDto = {
  schema_version: 1,
  service_version: '0.1.2',
  server_state: 'running',
  workspace: { selected: true, name: 'Orchester' },
}

const session: SessionBootstrapDto = {
  schema_version: 1,
  csrf_token: 'csrf-in-memory',
  expires_at: 1_800_000_000,
}

function httpStub(): HttpClient {
  return {
    request: vi.fn(),
    get: vi.fn(async (path: string) => (path === '/bootstrap' ? bootstrap : session)),
    post: vi.fn(async () => session),
    put: vi.fn(),
    patch: vi.fn(),
    delete: vi.fn(),
  } as HttpClient
}

describe('WebUI bootstrap store', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('renews a live desktop session before expiry and installs the fresh CSRF token', async () => {
    vi.useFakeTimers()
    const start = new Date('2026-12-16T00:00:00.000Z')
    vi.setSystemTime(start)
    const ttlSeconds = 8 * 60 * 60
    const firstExpiry = Math.floor(start.getTime() / 1000) + ttlSeconds
    // The server slides from the renewal instant (75% elapsed) by a full TTL.
    const secondExpiry = firstExpiry + ttlSeconds * 0.75
    const first: SessionBootstrapDto = { schema_version: 1, csrf_token: 'csrf-first', expires_at: firstExpiry }
    const second: SessionBootstrapDto = { schema_version: 1, csrf_token: 'csrf-second', expires_at: secondExpiry }
    const get = vi.fn(async (path: string) => {
      if (path === '/bootstrap') return bootstrap
      if (path === '/session') return second
      throw new Error(`unexpected GET ${path}`)
    })
    const post = vi.fn(async () => first)
    const http = {
      request: vi.fn(),
      get,
      post,
      put: vi.fn(),
      patch: vi.fn(),
      delete: vi.fn(),
    } as unknown as HttpClient
    const installCsrfToken = vi.fn()
    const store = createBootstrapStore({
      http,
      location: { hash: '#fragment_token=one-time-secret', pathname: '/workspace', search: '' },
      history: { state: null, replaceState: vi.fn() },
      installCsrfToken,
    })

    await store.load()
    expect(store.expiresAt.value).toBe(firstExpiry)
    expect(get).not.toHaveBeenCalledWith('/session')

    // Halfway through the lifetime nothing is renewed yet.
    await vi.advanceTimersByTimeAsync(ttlSeconds * 1000 * 0.5)
    expect(get).not.toHaveBeenCalledWith('/session')

    // At 75% the store asks the server to slide the session forward.
    await vi.advanceTimersByTimeAsync(ttlSeconds * 1000 * 0.25)
    expect(get).toHaveBeenCalledWith('/session')
    expect(store.expiresAt.value).toBe(secondExpiry)
    expect(installCsrfToken).toHaveBeenLastCalledWith('csrf-second')
    expect(JSON.stringify(store)).not.toContain('csrf-second')

    // The renewed expiry schedules the next renewal in turn.
    get.mockClear()
    await vi.advanceTimersByTimeAsync(ttlSeconds * 1000 * 0.75)
    expect(get).toHaveBeenCalledWith('/session')
  })

  it('does not schedule a renewal for an already expired bootstrap response', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-16T00:00:00.000Z'))
    const expired: SessionBootstrapDto = {
      schema_version: 1,
      csrf_token: 'csrf-expired',
      expires_at: Math.floor(Date.now() / 1000) - 60,
    }
    const get = vi.fn(async (path: string) => (path === '/bootstrap' ? bootstrap : expired))
    const http = { ...httpStub(), get } as unknown as HttpClient
    const store = createBootstrapStore({
      http,
      location: { hash: '', pathname: '/workspace', search: '' },
      history: { state: null, replaceState: vi.fn() },
      installCsrfToken: vi.fn(),
    })

    await store.load()
    expect(get).toHaveBeenCalledTimes(2)
    get.mockClear()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(get).not.toHaveBeenCalled()
  })

  it('removes a one-time fragment before exchanging it and keeps CSRF out of state', async () => {
    const http = httpStub()
    const replaceState = vi.fn()
    const installCsrfToken = vi.fn()
    const store = createBootstrapStore({
      http,
      location: {
        hash: '#fragment_token=one-time-secret',
        pathname: '/workspace',
        search: '?source=desktop',
      },
      history: { state: { boot: true }, replaceState },
      installCsrfToken,
    })

    await store.load()

    expect(replaceState).toHaveBeenCalledWith({ boot: true }, '', '/workspace?source=desktop')
    expect(http.post).toHaveBeenCalledWith('/auth/fragment', {
      schema_version: 1,
      fragment_token: 'one-time-secret',
    })
    expect(installCsrfToken).toHaveBeenCalledWith('csrf-in-memory')
    expect(store.status.value).toBe('ready')
    expect(store.context.value).toEqual(bootstrap)
    expect(JSON.stringify(store)).not.toContain('csrf-in-memory')
    expect(JSON.stringify(store)).not.toContain('one-time-secret')
  })

  it('opens a normal cookie session and exposes normalized failures', async () => {
    const http = httpStub()
    const store = createBootstrapStore({
      http,
      location: { hash: '', pathname: '/workspace', search: '' },
      history: { state: null, replaceState: vi.fn() },
      installCsrfToken: vi.fn(),
    })

    await store.load()
    expect(http.get).toHaveBeenCalledWith('/session')

    vi.mocked(http.get).mockRejectedValueOnce(new TypeError('Failed to fetch'))
    await store.load()
    expect(store.status.value).toBe('error')
    expect(store.error.value).toMatchObject({ code: 'network', retryable: true })
  })
})
