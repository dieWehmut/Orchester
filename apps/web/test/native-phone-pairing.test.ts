import { enableAutoUnmount, flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'

import PhonePairing from '../src/components/settings/PhonePairing.vue'
import SettingsView from '../src/views/SettingsView.vue'
import en from '../src/locales/en.json'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke }))

const labels = en.settings.pairing
const wifi = '192.168.1.21'
const ethernet = '10.2.0.7'
const state = { app: 'Orchester', port: 7337, ips: [wifi, ethernet], wifi: [wifi], online: true, used: false }
const code = '0123456789ab'
const qr = 'svg[role="img"]'
const reveal = '[data-reveal]'
const ticket = () => ({ code, expiresAt: Date.now() + 60_000, n: 41, cells: [0, 40, 82, 1680] })
let hidden = false

function deferred() {
  let resolve!: (value: unknown) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<unknown>((ok, fail) => { resolve = ok; reject = fail })
  return { promise, resolve, reject }
}

function button(wrapper: VueWrapper, label: string) {
  const match = wrapper.findAll('button').find(node => node.text() === label)
  if (!match) throw new Error('Missing button: ' + label)
  return match
}

function expectConcealed(wrapper: VueWrapper) {
  expect(wrapper.get('[data-local-code]').text()).toBe('•••• •••• ••••')
  expect(wrapper.find(qr).exists()).toBe(false)
  expect(wrapper.html()).not.toContain(code)
}

async function openPanel() {
  const wrapper = mount(PhonePairing)
  await flushPromises()
  return wrapper
}

function visibility(value: boolean) {
  hidden = value
  document.dispatchEvent(new Event('visibilitychange'))
}

enableAutoUnmount(afterEach)
beforeEach(() => {
  vi.useFakeTimers()
  hidden = false
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden)
  vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('No network in native pairing tests')))
  invoke.mockReset().mockResolvedValue(state)
})
afterEach(() => {
  expect(fetch).not.toHaveBeenCalled()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

describe('desktop phone pairing', () => {
  it('opens only the native surface, then starts and hides a code on explicit clicks', async () => {
    invoke.mockResolvedValueOnce({ ...state, online: false })
    const wrapper = await openPanel()
    expect(wrapper.find('[data-pairing-native]').exists()).toBe(true)
    expect(wrapper.find('iframe').exists()).toBe(false)
    expect(invoke.mock.calls).toEqual([['phone_pairing', { action: 'state' }]])
    expect(wrapper.get('option').text()).toMatch(/Wi-Fi.*192\.168\.1\.21:7337/)
    expect(wrapper.get(reveal).text()).toBe(labels.start)
    expectConcealed(wrapper)

    invoke.mockResolvedValueOnce(ticket())
    await wrapper.get(reveal).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: 'show', address: wifi })
    expect(wrapper.get('[data-local-code]').text()).toBe(code)
    expect(wrapper.get(qr).attributes('viewBox')).toBe('0 0 49 49')
    expect(wrapper.get(qr + ' path').attributes('d')).toContain('M44 44h1v1h-1z')
    expect(wrapper.get(reveal).text()).toBe(labels.hide)
    expect(wrapper.text()).toContain(labels.online)
    await wrapper.get(reveal).trigger('click')
    expectConcealed(wrapper)
    expect(invoke).toHaveBeenCalledTimes(2)
  })

  it('clears the old QR on address change, then requests the selected address and can renew', async () => {
    const wrapper = await openPanel()
    invoke.mockResolvedValueOnce(ticket())
    await wrapper.get(reveal).trigger('click')
    const first = wrapper.get(qr + ' path').attributes('d')
    await wrapper.get('select').setValue(ethernet)
    expectConcealed(wrapper)
    expect(invoke).toHaveBeenCalledTimes(2)

    invoke.mockResolvedValueOnce({ ...ticket(), cells: [1, 41, 200] })
    await wrapper.get(reveal).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: 'show', address: ethernet })
    expect(wrapper.get(qr + ' path').attributes('d')).not.toBe(first)

    const renewal = deferred()
    invoke.mockReturnValueOnce(renewal.promise)
    await button(wrapper, labels.renew).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: 'renew', address: ethernet })
    expectConcealed(wrapper)
    expect(wrapper.get('select').attributes('disabled')).toBeDefined()
    expect(wrapper.get(reveal).attributes('disabled')).toBeDefined()
    renewal.resolve({ ...ticket(), code: 'fedcba987654', cells: [4, 27] })
    await flushPromises()
    expect(wrapper.get('[data-local-code]').text()).toBe('fedcba987654')
    expect(wrapper.get('select').attributes('disabled')).toBeUndefined()
  })

  it('offers a retry after a connection error and waits for an available network address', async () => {
    invoke.mockRejectedValueOnce(new Error('private transport detail'))
    const wrapper = await openPanel()
    expect(wrapper.text()).toContain(labels.missing)
    expect(wrapper.text()).not.toContain('private transport detail')
    invoke.mockResolvedValueOnce({ ...state, ips: [], wifi: [] })
    await button(wrapper, labels.reload).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: 'state' })
    expect(wrapper.text()).toContain(labels.noNetwork)
    expect(wrapper.get(reveal).attributes('disabled')).toBeDefined()
    await vi.advanceTimersByTimeAsync(5000)
    expect(wrapper.get(reveal).text()).toBe(labels.show)
    expect(wrapper.get(reveal).attributes('disabled')).toBeUndefined()
    expectConcealed(wrapper)
  })

  it.each(['expired', 'busy', 'used', 'unavailable'] as const)('recovers after show reports %s', async reason => {
    const wrapper = await openPanel()
    invoke.mockRejectedValueOnce(reason)
    await wrapper.get(reveal).trigger('click')
    expect(wrapper.get('[role="alert"]').text()).toBe(labels[reason])
    expectConcealed(wrapper)
    invoke.mockResolvedValueOnce(ticket())
    const renew = reason === 'used' || reason === 'expired'
    await button(wrapper, renew ? labels.renew : labels.show).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: renew ? 'renew' : 'show', address: wifi })
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    expect(wrapper.get('[data-local-code]').text()).toBe(code)
  })

  it.each([{ app: 'Other' }, { port: 80 }, { ips: [null] }, { online: 'false' }])('rejects malformed device state %j', async value => {
    invoke.mockResolvedValueOnce({ ...state, ...value })
    const wrapper = await openPanel()
    expect(wrapper.text()).toContain(labels.missing)
    expect(wrapper.find(reveal).exists()).toBe(false)
  })

  it.each([{ code: 123456789012 }, { n: 20 }, { cells: [1681] }, { cells: [] }, { expiresAt: 0 }])(
    'never displays an invalid ticket %j', async value => {
      const wrapper = await openPanel()
      invoke.mockResolvedValueOnce({ ...ticket(), ...value })
      await wrapper.get(reveal).trigger('click')
      expectConcealed(wrapper)
      expect(wrapper.get('[role="alert"]').text()).toBe(labels.unavailable)
    },
  )

  it('can request a new code even when the last code was consumed and the service stopped', async () => {
    invoke.mockResolvedValueOnce({ ...state, used: true, online: false })
    const wrapper = await openPanel()
    expect(wrapper.get('[role="alert"]').text()).toBe(labels.used)
    invoke.mockResolvedValueOnce(ticket())
    await button(wrapper, labels.renew).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: 'renew', address: wifi })
    expect(wrapper.get('[data-local-code]').text()).toBe(code)
    expect(wrapper.text()).toContain(labels.online)
  })

  it('copies only the revealed code and clears the warning on a successful retry', async () => {
    const wrapper = await openPanel()
    const writeText = vi.fn().mockRejectedValueOnce(new Error('denied')).mockResolvedValueOnce(undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    const copy = 'button[aria-label="' + labels.copy + '"]'
    expect(wrapper.find(copy).exists()).toBe(false)
    invoke.mockResolvedValueOnce(ticket())
    await wrapper.get(reveal).trigger('click')
    await wrapper.get(copy).trigger('click')
    expect(wrapper.get('[role="alert"]').text()).toBe(labels.copyFailed)
    await wrapper.get(copy).trigger('click')
    expect(writeText.mock.calls).toEqual([[code], [code]])
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    await wrapper.get(reveal).trigger('click')
    expect(wrapper.find(copy).exists()).toBe(false)
  })

  it('conceals expired, used and offline tickets without automatically revealing replacements', async () => {
    const wrapper = await openPanel()
    invoke.mockResolvedValueOnce({ ...ticket(), expiresAt: Date.now() + 2000 })
    await wrapper.get(reveal).trigger('click')
    await vi.advanceTimersByTimeAsync(1000)
    expect(wrapper.text()).toContain('0:01')
    await vi.advanceTimersByTimeAsync(1000)
    expectConcealed(wrapper)
    expect(wrapper.get('[role="alert"]').text()).toBe(labels.expired)

    invoke.mockResolvedValueOnce(ticket()).mockResolvedValueOnce({ ...state, used: true })
    await button(wrapper, labels.renew).trigger('click')
    await vi.advanceTimersByTimeAsync(3000)
    expectConcealed(wrapper)
    expect(wrapper.get('[role="alert"]').text()).toBe(labels.used)
    invoke.mockResolvedValueOnce(ticket()).mockResolvedValueOnce({ ...state, online: false })
    await button(wrapper, labels.renew).trigger('click')
    await vi.advanceTimersByTimeAsync(5000)
    expectConcealed(wrapper)
    expect(wrapper.get(reveal).text()).toBe(labels.start)
  })

  it('ignores a previous state request when returning to the tab', async () => {
    const previous = deferred()
    invoke.mockReturnValueOnce(previous.promise)
    const wrapper = await openPanel()
    visibility(true)
    await vi.advanceTimersByTimeAsync(5000)
    expect(invoke).toHaveBeenCalledTimes(1)
    visibility(false)
    await flushPromises()
    expect(wrapper.get(reveal).text()).toBe(labels.show)
    previous.reject('unavailable')
    await flushPromises()
    expect(wrapper.text()).not.toContain(labels.missing)
    expectConcealed(wrapper)
  })

  it('drops late browser failures and pending code responses after the panel is hidden', async () => {
    const wrapper = await openPanel()
    const browser = deferred()
    const show = deferred()
    invoke.mockReturnValueOnce(browser.promise).mockReturnValueOnce(show.promise)
    await button(wrapper, labels.browser).trigger('click')
    expect(invoke).toHaveBeenLastCalledWith('phone_pairing', { action: 'browser' })
    await wrapper.get(reveal).trigger('click')
    window.dispatchEvent(new Event('pagehide'))
    browser.reject('unavailable')
    show.resolve(ticket())
    await flushPromises()
    expectConcealed(wrapper)
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
  })

  it('cancels a pending reveal on Escape and hides an already visible code on tab switch', async () => {
    const wrapper = await openPanel()
    const show = deferred()
    invoke.mockReturnValueOnce(show.promise)
    await wrapper.get(reveal).trigger('click')
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    show.resolve(ticket())
    await flushPromises()
    expectConcealed(wrapper)
    invoke.mockResolvedValueOnce(ticket())
    await wrapper.get(reveal).trigger('click')
    expect(wrapper.find(qr).exists()).toBe(true)
    visibility(true)
    await nextTick()
    expectConcealed(wrapper)
  })

  it('stops polling when leaving settings and does not restore a late code on re-entry', async () => {
    const wrapper = mount(SettingsView)
    expect(invoke).not.toHaveBeenCalled()
    await wrapper.get('[data-settings-nav-link="pairing"]').trigger('click')
    await flushPromises()
    const show = deferred()
    invoke.mockReturnValueOnce(show.promise)
    await wrapper.get(reveal).trigger('click')
    await wrapper.get('[data-settings-nav-link="appearance"]').trigger('click')
    expect(wrapper.find('[data-pairing-native]').exists()).toBe(false)
    await vi.advanceTimersByTimeAsync(5000)
    expect(invoke).toHaveBeenCalledTimes(2)
    await wrapper.get('[data-settings-nav-link="pairing"]').trigger('click')
    show.resolve(ticket())
    await flushPromises()
    expectConcealed(wrapper)
    expect(invoke).toHaveBeenCalledTimes(3)
  })
})
