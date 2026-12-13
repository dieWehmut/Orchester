import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, expect, it, vi } from 'vitest'
import CodexChooser from '../src/components/run/CodexChooser.vue'

const post = vi.hoisted(() => vi.fn())
vi.mock('../src/stores/app', () => ({ useAppStores: () => ({ http: { post } }) }))
const custom = { provider: 'orchester', model: 'shared', label: 'My model', detail: 'Local', available: true }
const official = { provider: 'openai', model: 'shared', label: 'GPT', detail: 'OpenAI', available: true }
const path = '/models/chatgpt/chooser'
const launch = '[data-launch]'
const row = '[data-choice="orchester/shared"]'
async function show() {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  const wrapper = mount(CodexChooser, { attachTo: document.body, global: { stubs: { teleport: true } } })
  await wrapper.get('[data-codex-chooser]').trigger('click')
  await flushPromises()
  return wrapper
}
afterEach(() => {
  document.body.replaceChildren()
  post.mockReset()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

it('keeps providers distinct, invalidates a revoked selection in place and stops polling on exit', async () => {
  post.mockResolvedValueOnce({ models: [custom, official] }).mockResolvedValue({ models: [official] })
  const ui = await show()
  try {
    expect(ui.findAll('[data-choice]')).toHaveLength(2)
    await ui.get(row).trigger('click')
    expect(ui.get(launch).attributes('disabled')).toBeUndefined()
    await vi.advanceTimersByTimeAsync(2000)
    expect(ui.find(row).exists()).toBe(false)
    expect(ui.get(launch).attributes('disabled')).toBeDefined()
    expect(ui.get('[role=alert]').text()).toContain('changed')
    await ui.get('[role=dialog]').trigger('keydown', { key: 'Escape' })
    await vi.advanceTimersByTimeAsync(4000)
    expect(post).toHaveBeenCalledTimes(2)
  } finally { ui.unmount() }
})

it('opens only after explicit confirmation, bound to the exact model and provider', async () => {
  post.mockResolvedValueOnce({ models: [custom, official] }).mockResolvedValueOnce({ opened: true })
  const ui = await show()
  try {
    await ui.get(row).trigger('click')
    expect(post).toHaveBeenCalledTimes(1)
    await ui.get(launch).trigger('click')
    await flushPromises()
    expect(post).toHaveBeenLastCalledWith(path, { op: 'open_chat', model: 'shared', provider: 'orchester' })
    expect(ui.find('[role=dialog]').exists()).toBe(false)
  } finally { ui.unmount() }
})

it('blocks unavailable models and never repeats a launch on lost acknowledgement', async () => {
  post.mockResolvedValue({ models: [official, { ...custom, available: false }] })
  const ui = await show()
  try {
    expect(ui.get(row).attributes('disabled')).toBeDefined()
    await ui.get('[data-choice="openai/shared"]').trigger('click')
    post.mockRejectedValueOnce(new Error('lost reply'))
    await ui.get(launch).trigger('click')
    await vi.advanceTimersByTimeAsync(5000)
    expect(ui.get('[role=alert]').text()).toContain('Check')
    expect(post.mock.calls.filter(c => c[1].op === 'open_chat')).toHaveLength(1)
  } finally { ui.unmount() }
})
