import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import type { Router } from 'vue-router'
import { afterEach, describe, expect, it, vi } from 'vitest'

import type { HttpClient } from '../src/api/http'
import type { ModelCatalogDto } from '@orchester/protokoll'
import { createAppRouter } from '../src/router'
import { createAppStores } from '../src/stores/app'
import WorkspaceView from '../src/views/WorkspaceView.vue'
import { MODEL_CATALOG_FIXTURE } from './fixtures/model-catalog'

/**
 * The composer's model menu should keep model configuration in the chat
 * context. The picker already owns the menu, so its Model settings action is
 * the opener for a modal dialog; the workspace route underneath must survive
 * the round trip.
 */
const mounted: VueWrapper[] = []

afterEach(() => {
  mounted.splice(0).forEach(wrapper => wrapper.unmount())
  document.body.replaceChildren()
  vi.restoreAllMocks()
})

async function mountWorkspace(catalog: ModelCatalogDto = MODEL_CATALOG_FIXTURE): Promise<{
  wrapper: VueWrapper
  router: Router
}> {
  const http = {
    get: vi.fn(async (path?: string) => {
      if (path === '/models') return catalog
      return {}
    }),
    post: vi.fn(async () => MODEL_CATALOG_FIXTURE),
    put: vi.fn(async () => MODEL_CATALOG_FIXTURE),
    delete: vi.fn(async () => MODEL_CATALOG_FIXTURE),
  } as unknown as HttpClient
  const stores = createAppStores({ http, agentStatusStreamFactory: null })
  stores.models.catalog = catalog
  stores.models.status = 'ready'

  const router = createAppRouter('memory')
  await router.push({ name: 'workspace' })
  await router.isReady()

  const wrapper = mount(WorkspaceView, {
    attachTo: document.body,
    global: { plugins: [stores, router] },
  })
  mounted.push(wrapper)
  await flushPromises()
  return { wrapper, router }
}

async function openModelSettings(wrapper: VueWrapper): Promise<HTMLButtonElement> {
  const trigger = wrapper.get<HTMLButtonElement>('[data-model-picker] [aria-haspopup="menu"]')
  trigger.element.focus()
  await trigger.trigger('click')
  await nextTick()

  const modelSection = document.querySelector<HTMLButtonElement>('[data-model-section="models"]')
  expect(modelSection, 'the model section should open from the picker').not.toBeNull()
  modelSection!.click()
  await nextTick()

  const settings = Array.from(document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'))
    .find(button => button.textContent?.trim() === 'Model settings')
  expect(settings, 'the model menu should expose Model settings').toBeDefined()
  settings!.focus()
  settings!.click()
  await nextTick()
  await flushPromises()
  return trigger.element
}

describe('WorkspaceView model settings dialog', () => {
  it('opens Model settings as a modal without leaving the workspace URL', async () => {
    const { wrapper, router } = await mountWorkspace()
    const before = router.currentRoute.value.fullPath
    expect(wrapper.findAll('[role="dialog"]')).toHaveLength(0)

    await openModelSettings(wrapper)

    const dialogs = wrapper.findAll('[role="dialog"]')
    expect(dialogs).toHaveLength(1)
    expect(dialogs[0]!.attributes('aria-modal')).toBe('true')
    expect(router.currentRoute.value.fullPath).toBe(before)
    expect(router.currentRoute.value.name).toBe('workspace')
  })

  it('removes the dialog and returns focus to the model menu trigger when closed', async () => {
    const { wrapper } = await mountWorkspace()
    const trigger = await openModelSettings(wrapper)
    const dialog = wrapper.get('[role="dialog"]')

    expect(dialog.attributes('aria-modal')).toBe('true')
    expect(dialog.element.contains(document.activeElement)).toBe(true)
    expect(document.activeElement).not.toBe(trigger)

    await dialog.get('[data-dialog-close]').trigger('click')
    await nextTick()
    await flushPromises()

    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger)
  })
})

  it('returns focus to the current setup control when no provider exists', async () => {
    const empty: ModelCatalogDto = {
      ...MODEL_CATALOG_FIXTURE,
      active: { state: 'not_configured' },
      selected_provider: null,
      providers: [],
      profiles: [],
    }
    const { wrapper } = await mountWorkspace(empty)
    const setup = wrapper.get<HTMLButtonElement>('[data-model-context-unavailable]')
    setup.element.focus()
    await setup.trigger('click')
    await nextTick()
    await flushPromises()

    expect(wrapper.get('[role="dialog"]').find('[data-provider-settings]').exists()).toBe(true)
    await wrapper.get('[role="dialog"] [data-dialog-close]').trigger('click')
    await nextTick()
    await flushPromises()

    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)
    expect(document.activeElement).toBe(wrapper.get('[data-model-context-unavailable]').element)
  })
