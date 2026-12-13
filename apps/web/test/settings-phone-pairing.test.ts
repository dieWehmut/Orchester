import { enableAutoUnmount, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import { resetAppearanceForTests } from '@orchester/design'

import PhonePairing from '../src/components/settings/PhonePairing.vue'
import SettingsView from '../src/views/SettingsView.vue'
import { resetPetVisibilityForTests } from '../src/features/pet'
import { createI18n } from '../src/i18n'

const PAIRING_URL = 'http://127.0.0.1:7337/pairing?embed=1'
const PAIRING_ORIGIN = 'http://127.0.0.1:7337'

enableAutoUnmount(afterEach)

beforeEach(() => {
  localStorage.clear()
  resetAppearanceForTests()
  resetPetVisibilityForTests()
})

/**
 * The phone pairing section.
 *
 * The service is embedded, never reimplemented here: the frame carries the
 * fixed loopback URL, mounts only while its section is in front, and the
 * handshake that clears the waiting note answers to the exact origin, the
 * mounted frame's own window and the agreed message type together. Nothing
 * on this surface claims a phone is connected.
 */
describe('the phone pairing settings section', () => {
  it('mounts the frame only while the reader is on the section', async () => {
    const wrapper = mount(SettingsView)

    // The nav offers the section, but the service is not reached from the
    // default screen.
    expect(wrapper.find('[data-settings-nav-link="pairing"]').exists()).toBe(true)
    expect(wrapper.find('[data-pairing-frame]').exists()).toBe(false)

    await wrapper.get('[data-settings-nav-link="pairing"]').trigger('click')

    const section = wrapper.get('[data-settings-section="pairing"]')
    expect(section.attributes('aria-selected')).toBe('true')
    expect(section.attributes('hidden')).toBeUndefined()
    const frame = wrapper.get('[data-pairing-frame]')
    expect(frame.attributes('src')).toBe(PAIRING_URL)
    expect(frame.attributes('title')).toBe('Orchester Phone Pairing')

    // Leaving the section takes the frame back out of the page.
    await wrapper.get('[data-settings-nav-link="appearance"]').trigger('click')
    expect(wrapper.find('[data-pairing-frame]').exists()).toBe(false)
  })

  it('opens the pairing section from a deep link', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/settings', name: 'settings', component: SettingsView }],
    })
    await router.push({ name: 'settings', query: { section: 'pairing' } })
    await router.isReady()

    const wrapper = mount(SettingsView, { global: { plugins: [router] } })

    expect(wrapper.get('[data-settings-section="pairing"]').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('[data-pairing-frame]').attributes('src')).toBe(PAIRING_URL)
  })

  it('finds the section through settings search in either language', async () => {
    const wrapper = mount(SettingsView)
    const search = wrapper.get('[data-settings-search] input')

    await search.setValue('pairing')
    expect(
      wrapper.findAll('[data-settings-nav-link]').map((node) => node.attributes('data-settings-nav-link')),
    ).toEqual(['pairing'])

    await search.setValue('手机')
    expect(
      wrapper.findAll('[data-settings-nav-link]').map((node) => node.attributes('data-settings-nav-link')),
    ).toEqual(['pairing'])
  })
})

describe('the pairing frame handshake', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  /** The window of the frame the component mounted, as jsdom provides it. */
  function frameWindow(wrapper: ReturnType<typeof mount>): Window {
    const frame = wrapper.get('[data-pairing-frame]').element as HTMLIFrameElement
    const content = frame.contentWindow
    if (!content) throw new Error('the mounted frame has no window')
    return content
  }

  function post(source: WindowProxy | null, origin: string, data: unknown): void {
    window.dispatchEvent(new MessageEvent('message', { origin, source, data }))
  }

  function mountPairing() {
    // Attached to the document so jsdom gives the iframe a real window the
    // source check can be tested against.
    return mount(PhonePairing, { attachTo: document.body })
  }

  it('embeds the fixed URL, reports waiting and offers no second pairing form', () => {
    const wrapper = mountPairing()

    expect(wrapper.get('[data-pairing-frame]').attributes('src')).toBe(PAIRING_URL)
    const waiting = wrapper.get('[data-pairing-waiting]')
    expect(waiting.attributes('role')).toBe('status')
    expect(wrapper.find('[data-pairing-timeout]').exists()).toBe(false)
    expect(wrapper.findAll('input')).toHaveLength(0)
    expect(wrapper.findAll('button')).toHaveLength(0)
  })

  it('accepts the ready signal only from the mounted frame at the exact origin', async () => {
    const wrapper = mountPairing()
    const content = frameWindow(wrapper)

    const foreign = document.createElement('iframe')
    document.body.appendChild(foreign)
    try {
      post(content, 'http://127.0.0.1:7338', { type: 'orchester-pairing-ready' })
      post(content, 'http://evil.example', { type: 'orchester-pairing-ready' })
      post(window, PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })
      post(foreign.contentWindow, PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })
      post(null, PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })
      post(content, PAIRING_ORIGIN, { type: 'something-else' })
      post(content, PAIRING_ORIGIN, 'orchester-pairing-ready')
      await nextTick()
      expect(wrapper.find('[data-pairing-waiting]').exists()).toBe(true)

      post(content, PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })
      await nextTick()
      expect(wrapper.find('[data-pairing-waiting]').exists()).toBe(false)

      // Readiness disarms the watchdog; quiet time afterwards changes nothing.
      vi.advanceTimersByTime(5000)
      await nextTick()
      expect(wrapper.find('[data-pairing-timeout]').exists()).toBe(false)
    } finally {
      foreign.remove()
    }
  })

  it('points at the Windows launcher after three quiet seconds and reloads on demand', async () => {
    const wrapper = mountPairing()
    const firstWindow = frameWindow(wrapper)
    const firstFrame = wrapper.get('[data-pairing-frame]').element

    vi.advanceTimersByTime(2999)
    await nextTick()
    expect(wrapper.find('[data-pairing-timeout]').exists()).toBe(false)

    vi.advanceTimersByTime(1)
    await nextTick()
    const timeout = wrapper.get('[data-pairing-timeout]')
    expect(timeout.attributes('role')).toBe('alert')
    expect(timeout.text()).toContain('Open.cmd')

    await wrapper.get('[data-pairing-reload]').trigger('click')
    expect(wrapper.find('[data-pairing-timeout]').exists()).toBe(false)
    expect(wrapper.find('[data-pairing-waiting]').exists()).toBe(true)
    // Reload remounts the frame rather than poking at the old document.
    expect(wrapper.get('[data-pairing-frame]').element).not.toBe(firstFrame)

    // The replaced frame's window no longer speaks for the section.
    post(firstWindow, PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })
    await nextTick()
    expect(wrapper.find('[data-pairing-waiting]').exists()).toBe(true)

    vi.advanceTimersByTime(2999)
    await nextTick()
    expect(wrapper.find('[data-pairing-timeout]').exists()).toBe(false)

    post(frameWindow(wrapper), PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })
    await nextTick()
    expect(wrapper.find('[data-pairing-waiting]').exists()).toBe(false)
    vi.advanceTimersByTime(5000)
    await nextTick()
    expect(wrapper.find('[data-pairing-timeout]').exists()).toBe(false)
  })

  it('stops the watchdog and the listener when the section unmounts', () => {
    const wrapper = mountPairing()
    expect(vi.getTimerCount()).toBeGreaterThan(0)

    wrapper.unmount()

    expect(vi.getTimerCount()).toBe(0)
    expect(() => post(null, PAIRING_ORIGIN, { type: 'orchester-pairing-ready' })).not.toThrow()
    vi.advanceTimersByTime(5000)
  })

  it('renders the Chinese copy and names the frame in the reader\'s language', async () => {
    const wrapper = mount(PhonePairing, {
      attachTo: document.body,
      global: { plugins: [createI18n('zh-CN')] },
    })

    expect(wrapper.get('[data-pairing-frame]').attributes('title')).toBe('Orchester 手机配对')

    vi.advanceTimersByTime(3000)
    await nextTick()
    const timeout = wrapper.get('[data-pairing-timeout]')
    expect(timeout.text()).toContain('Open.cmd')
    expect(wrapper.get('[data-pairing-reload]').text()).toContain('重新加载')
  })
})
