import {
  MODEL_CATALOG_SCHEMA_VERSION,
  type ModelCatalogDto,
} from '@orchester/protokoll'
import { describe, expect, it, vi } from 'vitest'

import type { HttpClient } from '../src/api/http'
import { createModelsApi } from '../src/api/models'

const catalog: ModelCatalogDto = {
  schema_version: MODEL_CATALOG_SCHEMA_VERSION,
  active: {
    state: 'configured',
    choice: {
      profile: null,
      provider: 'openai',
      provider_name: 'OpenAI',
      model: 'gpt-5.6',
      reasoning_effort: 'high',
      plan_reasoning_effort: null,
      service_tier: 'priority',
    },
  },
  selected_provider: 'openai',
  providers: [
    {
      id: 'openai',
      name: 'OpenAI',
      active: true,
      state: 'selectable',
      model: 'gpt-5.6',
      wire_api: 'responses',
      field: null,
      reason: null,
    },
  ],
  profiles: [],
}

describe('model catalog API client', () => {
  it('posts a provider as input and validates the returned catalog', async () => {
    const provider = { provider: 'relay', name: 'Relay', base_url: 'https://example.com/v1', wire_api: 'responses' as const, model: 'test-model', api_key: 'fake-test-key' }
    const post = vi.fn(async (): Promise<unknown> => catalog)
    const api = createModelsApi({ post } as unknown as HttpClient)
    await expect(api.saveProvider(provider)).resolves.toEqual(catalog)
    expect(post).toHaveBeenCalledWith('/models/providers', provider)
    post.mockResolvedValueOnce({ ...catalog, schema_version: 99 })
    await expect(api.saveProvider(provider)).rejects.toMatchObject({ code: 'runtime_error' })
  })
  it('loads and validates the scoped model catalog', async () => {
    const get = vi.fn(async () => catalog)
    const api = createModelsApi({ get } as unknown as HttpClient)

    await expect(api.catalog()).resolves.toEqual(catalog)
    expect(get).toHaveBeenCalledWith('/models')
  })

  it('discovers models by encoded provider id without putting credentials in the request', async () => {
    const discovery = { models: [{ model: 'model-one', display_name: 'Model One' }] }
    const post = vi.fn(async () => discovery)
    const api = createModelsApi({ post } as unknown as HttpClient)
    const controller = new AbortController()

    await expect(api.discoverProvider('relay/team', { signal: controller.signal })).resolves.toEqual(discovery)

    expect(post).toHaveBeenCalledWith(
      '/models/providers/relay%2Fteam/discover',
      {},
      { signal: controller.signal },
    )
  })

  it('rejects a malformed provider discovery response', async () => {
    const api = createModelsApi({
      post: vi.fn(async () => ({ models: [{ id: 'missing-model-field' }] })),
    } as unknown as HttpClient)

    await expect(api.discoverProvider('relay')).rejects.toMatchObject({
      code: 'runtime_error',
      retryable: false,
    })
  })

  it('forwards an AbortSignal without changing the endpoint', async () => {
    const get = vi.fn(async () => catalog)
    const api = createModelsApi({ get } as unknown as HttpClient)
    const controller = new AbortController()

    await api.catalog({ signal: controller.signal })

    expect(get).toHaveBeenCalledWith('/models', { signal: controller.signal })
  })

  it('rejects malformed and schema-incompatible payloads', async () => {
    const malformed = { ...catalog, schema_version: 99 }
    const api = createModelsApi({ get: vi.fn(async () => malformed) } as unknown as HttpClient)

    await expect(api.catalog()).rejects.toMatchObject({
      code: 'runtime_error',
      retryable: false,
    })
  })

  it('sends a selection to the runtime and reads back the catalog it produces', async () => {
    const put = vi.fn(async () => catalog)
    const api = createModelsApi({ put } as unknown as HttpClient)

    await expect(api.select({ provider: 'openai', effort: 'low' })).resolves.toEqual(catalog)
    // The runtime answers with the catalog its choice produces, so the caller
    // never has to guess what the selection did.
    expect(put).toHaveBeenCalledWith('/models/selection', {
      provider: 'openai',
      effort: 'low',
    })
  })

  it('refuses a selection response it cannot read', async () => {
    const api = createModelsApi({
      put: vi.fn(async () => ({ schema_version: 1 })),
    } as unknown as HttpClient)

    await expect(api.select({ profile: 'review' })).rejects.toMatchObject({
      code: 'runtime_error',
      retryable: false,
    })
  })
})

it('discovers a provider draft without saving its credentials', async () => {
  const controller = new AbortController()
  const post = vi.fn(async () => ({ models: [{ model: 'draft-model' }] }))
  const api = createModelsApi({ post } as unknown as HttpClient)
  await expect(api.discoverDraftProvider({ provider: 'draft', name: 'Draft', base_url: 'https://example.com/v1', wire_api: 'responses', api_key: 'fixture-key' }, { signal: controller.signal })).resolves.toEqual({ models: [{ model: 'draft-model' }] })
  expect(post).toHaveBeenCalledWith('/models/discover', { provider: 'draft', name: 'Draft', base_url: 'https://example.com/v1', wire_api: 'responses', api_key: 'fixture-key' }, { signal: controller.signal })
})
