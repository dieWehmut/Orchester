import { flushPromises, mount, type DOMWrapper, type VueWrapper } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ModelCatalogDto, ProviderDetailsDto } from '@orchester/protokoll'

import type { HttpClient } from '../src/api/http'
import ProviderSettings from '../src/components/settings/ProviderSettings.vue'
import { createAppStores } from '../src/stores/app'
import { MODEL_CATALOG_FIXTURE } from './fixtures/model-catalog'

const EMPTY_CATALOG: ModelCatalogDto = {
  schema_version: 1,
  active: { state: 'not_configured' },
  selected_provider: null,
  providers: [],
  profiles: [],
}
const PROVIDER_DETAILS: ProviderDetailsDto = {
  provider: 'openai',
  name: 'OpenAI',
  base_url: 'https://openai.example/v1',
  wire_api: 'responses',
  models: [
    { profile: 'openai.review', model: 'gpt-review', display_name: 'GPT Review', input_types: ['text'] },
  ],
}
const wrappers: Array<VueWrapper> = []

interface SetupOverrides {
  get?: ReturnType<typeof vi.fn>
  post?: ReturnType<typeof vi.fn>
  put?: ReturnType<typeof vi.fn>
  remove?: ReturnType<typeof vi.fn>
}

function setup(overrides: SetupOverrides = {}) {
  const get = overrides.get ?? vi.fn(async (path?: string): Promise<ModelCatalogDto> => {
    if (path === '/models') return EMPTY_CATALOG
    throw new Error(`Unexpected GET ${path}`)
  })
  const post = overrides.post ?? vi.fn(async (_path: string, _body?: unknown, _options?: unknown): Promise<unknown> => MODEL_CATALOG_FIXTURE)
  const put = overrides.put ?? vi.fn(async (_path: string, _body?: unknown): Promise<unknown> => MODEL_CATALOG_FIXTURE)
  const remove = overrides.remove ?? vi.fn(async (_path?: string): Promise<unknown> => EMPTY_CATALOG)
  const stores = createAppStores({
    http: { get, post, put, delete: remove } as unknown as HttpClient,
    agentStatusStreamFactory: null,
  })
  const errors: unknown[] = []
  const wrapper = mount(ProviderSettings, {
    global: {
      plugins: [stores],
      config: { errorHandler: error => errors.push(error) },
    },
  })
  wrappers.push(wrapper)
  return { wrapper, stores, get, post, put, remove, errors }
}

function dialogByTitle(wrapper: VueWrapper, title: string): DOMWrapper<Element> {
  const matches = wrapper.findAll('[role="dialog"]').filter(dialog => dialog.get('h2').text().trim() === title)
  if (matches.length !== 1) {
    const titles = wrapper.findAll('[role="dialog"]').map(dialog => dialog.get('h2').text().trim())
    throw new Error(`Expected one dialog titled "${title}", found ${titles.length}: ${titles.join(', ')}`)
  }
  return matches[0]!
}

function buttonByText(root: { findAll(selector: string): DOMWrapper<Element>[] }, text: string): DOMWrapper<Element> {
  const matches = root.findAll('button').filter(button => button.text().trim() === text)
  if (matches.length !== 1) throw new Error(`Expected one button labelled "${text}", found ${matches.length}`)
  return matches[0]!
}

function buttonByAriaLabel(root: DOMWrapper<Element>, label: string): DOMWrapper<Element> {
  const matches = root.findAll('button').filter(button => button.attributes('aria-label') === label)
  if (matches.length !== 1) throw new Error(`Expected one button named "${label}", found ${matches.length}`)
  return matches[0]!
}

function modelButtons(dialog: DOMWrapper<Element>): DOMWrapper<Element>[] {
  return dialog.findAll('button').filter(button => button.attributes('aria-label')?.startsWith('Model settings:') === true)
}

function inputByPlaceholder(root: DOMWrapper<Element>, placeholder: string): DOMWrapper<Element> {
  const matches = root.findAll('input').filter(input => input.attributes('placeholder') === placeholder)
  if (matches.length !== 1) throw new Error(`Expected one input with placeholder "${placeholder}", found ${matches.length}`)
  return matches[0]!
}

function savedProviderRow(wrapper: VueWrapper, name: string): DOMWrapper<Element> {
  const row = wrapper.get('[data-provider-list]').findAll('li').find(item => item.text().includes(name))
  if (!row) throw new Error(`Expected a saved provider row for ${name}`)
  return row
}

async function openNewProvider(wrapper: VueWrapper): Promise<DOMWrapper<Element>> {
  await buttonByText(wrapper, 'Add model service').trigger('click')
  await flushPromises()
  return dialogByTitle(wrapper, 'Add model service')
}

async function fillProvider(
  dialog: DOMWrapper<Element>,
  values: { id?: string; name?: string; endpoint?: string; key?: string } = {},
): Promise<void> {
  await dialog.get('#provider-id').setValue(values.id ?? 'test-relay')
  await dialog.get('#provider-name').setValue(values.name ?? 'Test relay')
  await dialog.get('#provider-endpoint').setValue(values.endpoint ?? 'https://example.com/v1')
  await dialog.get('#provider-key').setValue(values.key ?? 'fake-test-key')
}

async function discoverModels(providerDialog: DOMWrapper<Element>): Promise<void> {
  await buttonByText(providerDialog, 'Fetch available models').trigger('click')
  await flushPromises()
}

async function openExistingProvider(wrapper: VueWrapper, name: string): Promise<DOMWrapper<Element>> {
  const row = savedProviderRow(wrapper, name)
  await buttonByAriaLabel(row, 'Edit model service').trigger('click')
  await flushPromises()
  return dialogByTitle(wrapper, 'Edit model service')
}

afterEach(() => {
  wrappers.splice(0).forEach(wrapper => wrapper.unmount())
})

describe('provider settings dialogs', () => {
  it('loads an empty catalog and opens the new provider form in a dialog', async () => {
    const { wrapper, get } = setup()
    await flushPromises()

    expect(get).toHaveBeenCalledWith('/models')
    expect(wrapper.get('[data-provider-settings]').text()).toContain('No model service is configured')
    expect(wrapper.find('[data-provider-form]').exists()).toBe(false)

    const dialog = await openNewProvider(wrapper)
    expect(dialog.attributes('aria-modal')).toBe('true')
    expect(dialog.get('#provider-id').element).toHaveProperty('labels', expect.any(NodeList))
    expect(dialog.get('#provider-name').element).toHaveProperty('labels', expect.any(NodeList))
    expect(dialog.get('#provider-endpoint').element).toHaveProperty('labels', expect.any(NodeList))
    expect(dialog.get('#provider-key').attributes('type')).toBe('password')
  })

  it('opens model selection after a fetch and leaves the provider list unchanged', async () => {
    let finish!: (value: unknown) => void
    const post = vi.fn(() => new Promise<unknown>(resolve => { finish = resolve }))
    const { wrapper } = setup({ post })
    await flushPromises()
    const providerDialog = await openNewProvider(wrapper)
    await fillProvider(providerDialog)

    expect(modelButtons(providerDialog)).toHaveLength(0)
    await discoverModels(providerDialog)

    expect(post).toHaveBeenCalledWith('/models/discover', {
      provider: 'test-relay',
      name: 'Test relay',
      base_url: 'https://example.com/v1',
      wire_api: 'responses',
      api_key: 'fake-test-key',
    }, { signal: expect.any(AbortSignal) })
    const selectionDialog = dialogByTitle(wrapper, 'Choose models')
    expect(selectionDialog.get('[role="status"]').text()).toContain('Fetching models')
    expect(buttonByText(providerDialog, 'Save').attributes('disabled')).toBeDefined()
    expect(modelButtons(providerDialog)).toHaveLength(0)

    finish({
      models: [
        { model: 'model-one', display_name: 'Model One' },
        { model: 'model-two', display_name: 'Model Two' },
      ],
    })
    await flushPromises()

    expect(dialogByTitle(wrapper, 'Choose models').findAll('input[type="checkbox"]')).toHaveLength(2)
    expect(modelButtons(providerDialog)).toHaveLength(0)
  })

  it('filters and selects models before adding only the selected ones to the provider', async () => {
    const post = vi.fn(async () => ({
      models: [
        { model: 'model-one', display_name: 'Model One' },
        { model: 'model-two', display_name: 'Model Two' },
        { model: 'model-three', display_name: 'Model Three' },
      ],
    }))
    const { wrapper } = setup({ post })
    await flushPromises()
    const providerDialog = await openNewProvider(wrapper)
    await fillProvider(providerDialog)
    await discoverModels(providerDialog)

    const selectionDialog = dialogByTitle(wrapper, 'Choose models')
    const search = selectionDialog.get('input[type="search"][aria-label="Search models"]')
    await search.setValue('two')
    expect(selectionDialog.findAll('input[type="checkbox"]')).toHaveLength(1)

    await buttonByText(selectionDialog, 'Select all').trigger('click')
    expect((selectionDialog.get('input[type="checkbox"]').element as HTMLInputElement).checked).toBe(true)

    await search.setValue('')
    const threeRow = selectionDialog.findAll('li').find(row => row.text().includes('Model Three'))
    expect(threeRow).toBeDefined()
    await threeRow!.get('input[type="checkbox"]').setValue(true)
    await buttonByText(selectionDialog.get('footer'), 'Update list').trigger('click')
    await flushPromises()

    expect(wrapper.findAll('[role="dialog"]').some(dialog => dialog.get('h2').text() === 'Choose models')).toBe(false)
    expect(modelButtons(providerDialog).map(button => button.attributes('aria-label'))).toEqual([
      'Model settings: Model Two',
      'Model settings: Model Three',
    ])
  })

  it('cancels model selection and the provider draft without changing either list', async () => {
    const post = vi.fn(async () => ({ models: [{ model: 'model-one', display_name: 'Model One' }] }))
    const { wrapper, put } = setup({ post })
    await flushPromises()
    const providerDialog = await openNewProvider(wrapper)
    await fillProvider(providerDialog)
    await discoverModels(providerDialog)

    const selectionDialog = dialogByTitle(wrapper, 'Choose models')
    await selectionDialog.get('input[type="checkbox"]').setValue(true)
    await buttonByText(selectionDialog.get('footer'), 'Cancel').trigger('click')
    await flushPromises()
    expect(dialogByTitle(wrapper, 'Add model service').exists()).toBe(true)
    expect(modelButtons(providerDialog)).toHaveLength(0)

    await buttonByText(providerDialog.get('.provider-settings__form-actions'), 'Cancel').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[role="dialog"]')).toHaveLength(0)
    expect(post).toHaveBeenCalledTimes(1)
    expect(put).not.toHaveBeenCalled()
  })

  it('opens model settings in a modal dialog and keeps the provider editor in place', async () => {
    const post = vi.fn(async () => ({ models: [{ model: 'manual-model', display_name: 'Manual Model' }] }))
    const { wrapper, errors } = setup({ post })
    await flushPromises()
    const providerDialog = await openNewProvider(wrapper)
    await fillProvider(providerDialog)
    await discoverModels(providerDialog)
    const selectionDialog = dialogByTitle(wrapper, 'Choose models')
    await buttonByText(selectionDialog, 'Select all').trigger('click')
    await buttonByText(selectionDialog.get('footer'), 'Update list').trigger('click')
    await flushPromises()

    expect(modelButtons(providerDialog)).toHaveLength(1)
    const hrefBefore = window.location.href
    await modelButtons(providerDialog)[0]!.trigger('click')
    await flushPromises()

    expect(errors.map(error => error instanceof DOMException ? error.name : String(error))).toEqual([])
    expect(window.location.href).toBe(hrefBefore)
    expect(dialogByTitle(wrapper, 'Edit model: Manual Model').attributes('aria-modal')).toBe('true')
    expect(dialogByTitle(wrapper, 'Add model service').exists()).toBe(true)
  })

  it('saves a valid new provider and exposes busy state without retaining the API key', async () => {
    let finish!: (catalog: ModelCatalogDto) => void
    const post = vi.fn((path: string) => path === '/models/discover'
      ? Promise.resolve({ models: [{ model: 'test-model', display_name: 'Test Model' }] })
      : new Promise<ModelCatalogDto>(resolve => { finish = resolve }))
    const { wrapper, stores } = setup({ post })
    await flushPromises()
    const providerDialog = await openNewProvider(wrapper)
    await fillProvider(providerDialog)
    await discoverModels(providerDialog)
    const selectionDialog = dialogByTitle(wrapper, 'Choose models')
    await buttonByText(selectionDialog, 'Select all').trigger('click')
    await buttonByText(selectionDialog.get('footer'), 'Update list').trigger('click')
    await flushPromises()

    await providerDialog.get('[data-provider-form]').trigger('submit')

    expect(post).toHaveBeenCalledWith('/models/providers', expect.objectContaining({
      provider: 'test-relay',
      name: 'Test relay',
      base_url: 'https://example.com/v1',
      wire_api: 'responses',
      api_key: 'fake-test-key',
      model: 'test-model',
    }))
    expect((providerDialog.get('#provider-key').element as HTMLInputElement).value).toBe('')
    expect(providerDialog.get('button[type="submit"]').attributes('aria-busy')).toBe('true')
    expect(stores.models.catalog).toEqual(EMPTY_CATALOG)

    finish(MODEL_CATALOG_FIXTURE)
    await flushPromises()

    expect(wrapper.findAll('[role="dialog"]')).toHaveLength(0)
    expect(wrapper.text()).toContain('Model settings saved')
    expect(stores.models.catalog).toEqual(MODEL_CATALOG_FIXTURE)
    expect(JSON.stringify(stores.models.$state)).not.toContain('fake-test-key')
  })

  it('edits and saves an existing provider without resending its saved credential', async () => {
    const get = vi.fn(async (path?: string): Promise<unknown> => {
      if (path === '/models') return EMPTY_CATALOG
      if (path === '/models/providers/openai') return PROVIDER_DETAILS
      throw new Error(`Unexpected GET ${path}`)
    })
    const { wrapper, stores, put, errors } = setup({ get })
    await flushPromises()
    stores.models.catalog = MODEL_CATALOG_FIXTURE
    await flushPromises()

    const providerDialog = await openExistingProvider(wrapper, 'OpenAI')
    expect(get).toHaveBeenCalledWith('/models/providers/openai')
    expect(providerDialog.get('#provider-id').attributes('readonly')).toBeDefined()
    expect((providerDialog.get('#provider-key').element as HTMLInputElement).value).toBe('')

    await modelButtons(providerDialog)[0]!.trigger('click')
    await flushPromises()
    expect(errors.map(error => error instanceof DOMException ? error.name : String(error))).toEqual([])
    const modelDialog = dialogByTitle(wrapper, 'Edit model: GPT Review')
    await inputByPlaceholder(modelDialog, 'Display name').setValue('GPT Review Updated')
    await buttonByText(modelDialog.get('footer'), 'Save').trigger('click')
    await flushPromises()
    await providerDialog.get('[data-provider-form]').trigger('submit')
    await flushPromises()

    expect(put).toHaveBeenCalledWith('/models/providers/openai', expect.objectContaining({
      provider: 'openai',
      models: [expect.objectContaining({ profile: 'openai.review', model: 'gpt-review', display_name: 'GPT Review Updated' })],
    }))
    expect((put.mock.calls[0]![1] as Record<string, unknown>)).not.toHaveProperty('api_key')
  })

  it('discovers against the saved provider endpoint unless a replacement key is entered', async () => {
    const get = vi.fn(async (path?: string): Promise<unknown> => {
      if (path === '/models') return EMPTY_CATALOG
      if (path === '/models/providers/openai') return PROVIDER_DETAILS
      throw new Error(`Unexpected GET ${path}`)
    })
    const post = vi.fn(async (_path: string, _body?: unknown, _options?: unknown) => ({ models: [{ model: 'new-model' }] }))
    const { wrapper, stores } = setup({ get, post })
    await flushPromises()
    stores.models.catalog = MODEL_CATALOG_FIXTURE
    await flushPromises()

    const providerDialog = await openExistingProvider(wrapper, 'OpenAI')
    await discoverModels(providerDialog)
    expect(post).toHaveBeenLastCalledWith('/models/providers/openai/discover', {}, { signal: expect.any(AbortSignal) })
    await buttonByText(dialogByTitle(wrapper, 'Choose models').get('footer'), 'Cancel').trigger('click')
    await flushPromises()

    await providerDialog.get('#provider-endpoint').setValue('https://draft.example/v1')
    await providerDialog.get('#provider-key').setValue('temporary-key')
    await discoverModels(providerDialog)
    expect(post).toHaveBeenLastCalledWith('/models/discover', {
      provider: 'openai',
      name: 'OpenAI',
      base_url: 'https://draft.example/v1',
      wire_api: 'responses',
      api_key: 'temporary-key',
    }, { signal: expect.any(AbortSignal) })
  })

  it('discards a stale discovery response after the provider draft is canceled', async () => {
    let finish!: (value: unknown) => void
    const post = vi.fn(() => new Promise<unknown>(resolve => { finish = resolve }))
    const { wrapper } = setup({ post })
    await flushPromises()
    const firstDialog = await openNewProvider(wrapper)
    await fillProvider(firstDialog, { id: 'first-relay', name: 'First Relay' })
    await discoverModels(firstDialog)
    const signal = ((post.mock.calls[0] as unknown[])[2] as { signal: AbortSignal }).signal

    await buttonByText(firstDialog.get('.provider-settings__form-actions'), 'Cancel').trigger('click')
    await flushPromises()
    expect(signal.aborted).toBe(true)

    const secondDialog = await openNewProvider(wrapper)
    await fillProvider(secondDialog, { id: 'second-relay', name: 'Second Relay' })
    finish({ models: [{ model: 'stale-model', display_name: 'Stale Model' }] })
    await flushPromises()

    expect(wrapper.findAll('[role="dialog"]').some(dialog => dialog.get('h2').text() === 'Choose models')).toBe(false)
    expect(dialogByTitle(wrapper, 'Add model service').exists()).toBe(true)
    expect(modelButtons(secondDialog)).toHaveLength(0)
  })

  it('keeps the existing catalog visible when a refresh fails and recovers on the next refresh', async () => {
    const { wrapper, get } = setup()
    await flushPromises()
    get.mockRejectedValueOnce(new TypeError('offline'))

    await buttonByText(wrapper, 'Refresh').trigger('click')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('Unable to')

    await buttonByText(wrapper, 'Refresh').trigger('click')
    await flushPromises()
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    expect(get).toHaveBeenCalledTimes(3)
  })

  it('confirms deletion for the saved provider selected in the catalog', async () => {
    const remove = vi.fn(async () => EMPTY_CATALOG)
    const { wrapper, stores } = setup({ remove })
    await flushPromises()
    stores.models.catalog = MODEL_CATALOG_FIXTURE
    await flushPromises()

    const row = savedProviderRow(wrapper, 'OpenAI')
    await buttonByAriaLabel(row, 'Delete model service').trigger('click')
    const confirmation = dialogByTitle(wrapper, 'Delete model service')
    expect(remove).not.toHaveBeenCalled()
    await buttonByText(confirmation.get('footer'), 'Confirm delete').trigger('click')
    await flushPromises()

    expect(remove).toHaveBeenCalledWith('/models/providers/openai')
    expect(stores.models.catalog).toEqual(EMPTY_CATALOG)
  })
})

describe('Orchester desktop model sharing', () => {
  const model = {
    id: 'e'.repeat(64), protocol: 'responses', provider_name: 'Relay', provider: 'relay',
    display_name: 'Existing model', model: 'my-model', destination: 'https://example.com',
  }
  const grant = { id: model.id, alias: 'review', role: 'Reviewer', max_tokens: 2048, timeout_ms: 60000, picker: false }
  const state = { schema_version: 1, gateway_running: true, revision: 0, models: [model], collaborators: [] }
  it('lists existing models on demand and separates native and excerpt-only access', async () => {
    const get = vi.fn(async (path: string) => path === '/models' ? EMPTY_CATALOG : state)
    const put = vi.fn(async (_url: string, data: { revision: number; collaborators: unknown[] }) =>
      ({ ...state, revision: data.revision + 1, collaborators: data.collaborators }))
    const { wrapper } = setup({ get, put })
    await flushPromises()
    expect(get.mock.calls.map(c => c[0])).not.toContain('/models/chatgpt')
    await wrapper.get('[data-open-sharing]').trigger('click')
    await flushPromises()
    expect(wrapper.get('#share-model').text()).toContain('Existing model')
    await wrapper.get('[data-add-grant]').trigger('click')
    expect(wrapper.get('[data-grant]').text()).toContain('https://example.com')
    expect((wrapper.get('[data-picker]').element as HTMLInputElement).checked).toBe(false)
    await wrapper.get('input[name="alias"]').setValue('review')
    await wrapper.get('[data-picker]').setValue(true)
    expect(wrapper.get('[data-gateway-status]').text()).toContain('online')
    await wrapper.get('[data-save-grants]').trigger('click')
    await flushPromises()
    expect(put).toHaveBeenCalledWith('/models/chatgpt', { revision: 0, collaborators: [{ ...grant, picker: true }] })
    await wrapper.get('[data-remove-grant]').trigger('click')
    await wrapper.get('[data-save-grants]').trigger('click')
    await flushPromises()
    expect(put).toHaveBeenLastCalledWith('/models/chatgpt', { revision: 1, collaborators: [] })
  })
  it('blocks duplicate aliases and supports removal of stale models', async () => {
    const get = vi.fn(async (path: string) => path === '/models' ? EMPTY_CATALOG : {
      ...state, collaborators: [{ ...grant, id: 'unknown' }],
    })
    const { wrapper } = setup({ get })
    await wrapper.get('[data-open-sharing]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('unavailable')
    await wrapper.get('[data-remove-grant]').trigger('click')
    await wrapper.get('[data-add-grant]').trigger('click')
    await wrapper.get('[data-add-grant]').trigger('click')
    await wrapper.findAll('input[name="alias"]')[1]!.setValue('my-model')
    expect(wrapper.get('[data-save-grants]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[role="alert"]').text()).toContain('unique')
  })
})
