import {
  AGENT_FLEET_FIXTURE,
  type BootstrapDto,
  type SessionDetailDto,
  type SessionSummaryDto,
  eventId,
  runId,
  UI_SCHEMA_VERSION,
  type UiEventEnvelope,
} from '@orchester/protokoll'
import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'

import type { HttpClient } from '../src/api/http'
import { createAppStores } from '../src/stores/app'
import WorkspaceView from '../src/views/WorkspaceView.vue'
import { createAppRouter } from '../src/router'
import { MODEL_CATALOG_FIXTURE } from './fixtures/model-catalog'

const summary: SessionSummaryDto = {
  id: 's-11111111111111111111111111111111',
  source: 'delegate',
  recorded_at_unix: 1_700_000_000,
  title: 'Inspect the runtime',
  agent: 'codex',
  model: 'gpt-5',
  outcome: 'success',
  resumable: true,
}

const detail: SessionDetailDto = {
  ...summary,
  schema_version: 1,
  prompt: 'Inspect the runtime boundaries.',
  final_text: 'The runtime boundary is isolated.',
  usage: {
    input_tokens: 20,
    output_tokens: 10,
    cached_input_tokens: 5,
    reasoning_output_tokens: 2,
  },
}

describe('WorkspaceView', () => {
  it('opens model setup from the composer in a dialog without navigating', async () => {
    const get = vi.fn(async (path: string) => path === '/models' ? MODEL_CATALOG_FIXTURE : {})
    const stores = createAppStores({ http: { get } as unknown as HttpClient, agentStatusStreamFactory: null })
    stores.models.catalog = MODEL_CATALOG_FIXTURE
    stores.models.status = 'ready'
    const router = createAppRouter('memory')
    await router.push({ name: 'workspace' })
    await router.isReady()
    const push = vi.spyOn(router, 'push')
    const wrapper = mount(WorkspaceView, { attachTo: document.body, global: { plugins: [stores, router] } })
    await wrapper.get('[data-model-picker] [aria-haspopup="menu"]').trigger('click')
    await nextTick()
    document.querySelector<HTMLButtonElement>('[data-model-section="models"]')!.click()
    await nextTick()
    const settings = [...document.querySelectorAll<HTMLButtonElement>('[data-model-submenu] button')]
      .find(button => button.textContent === 'Model settings')!
    settings.click()
    await flushPromises()
    expect(router.currentRoute.value.name).toBe('workspace')
    expect(push).not.toHaveBeenCalled()
    const dialog = document.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')
    expect(dialog?.getAttribute('role')).toBe('dialog')
    expect(dialog?.getAttribute('aria-modal')).toBe('true')
    expect(dialog?.querySelector('[data-provider-settings]')).not.toBeNull()
    dialog?.querySelector<HTMLButtonElement>('[data-dialog-close]')?.click()
    await flushPromises()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(document.activeElement).toBe(wrapper.get('[data-model-picker] > button').element)
    wrapper.unmount()
  })

  it('retries an unavailable catalog from the composer', async () => {
    const get = vi.fn(async () => MODEL_CATALOG_FIXTURE)
    const stores = createAppStores({ http: { get } as unknown as HttpClient, agentStatusStreamFactory: null })
    stores.models.status = 'error'
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })
    await wrapper.get('[data-model-context-unavailable]').trigger('click')
    await flushPromises()
    expect(get).toHaveBeenCalledWith('/models')
    expect(stores.models.status).toBe('ready')
    wrapper.unmount()
  })
  it('hides the centered mark as soon as the active run starts', async () => {
    const stores = createAppStores()
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    expect(wrapper.get('[data-orchester-mark]')).toBeTruthy()
    stores.run.conversationStarted.value = true
    await nextTick()

    expect(wrapper.find('[data-orchester-mark]').exists()).toBe(false)
    expect(wrapper.get('[data-run-awaiting-events]')).toBeTruthy()
  })

  it('names the composer state from the run store lifecycle', async () => {
    const stores = createAppStores()
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    expect(wrapper.get('[data-run-composer]').attributes('data-composer-state')).toBe('idle')

    stores.run.lifecycle.value = 'submitting'
    await nextTick()
    expect(wrapper.get('[data-run-composer]').attributes('data-composer-state')).toBe('submitting')

    stores.run.lifecycle.value = 'running'
    await nextTick()
    expect(wrapper.get('[data-run-composer]').attributes('data-composer-state')).toBe('running')

    stores.run.lifecycle.value = 'cancelling'
    await nextTick()
    expect(wrapper.get('[data-run-composer]').attributes('data-composer-state')).toBe('cancelling')
  })

  it('places the agent fleet below sessions in the shared left rail', () => {
    const stores = createAppStores()
    stores.agents.snapshot = AGENT_FLEET_FIXTURE
    stores.agents.status = 'ready'
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    expect(wrapper.get('[data-pane="sessions"] [data-agent-fleet]')).toBeTruthy()
    expect(wrapper.get('[data-pane="sessions"] [data-agent-id="codex-main"]')).toBeTruthy()
  })

  it('replaces the fleet rail with the selected provider conversation navigation', async () => {
    const stores = createAppStores()
    stores.agents.snapshot = AGENT_FLEET_FIXTURE
    stores.agents.status = 'ready'
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    await wrapper.get('[data-agent-id="codex-main"] button').trigger('click')

    expect(wrapper.get('[data-activity-sidebar]').text()).toContain('Codex')
    expect(wrapper.get('[data-reader-provider]').attributes('data-reader-provider')).toBe('codex')
    expect(wrapper.find('[data-agent-fleet]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('opens the agent context inspector after selecting an agent', async () => {
    const stores = createAppStores()
    stores.agents.snapshot = AGENT_FLEET_FIXTURE
    stores.agents.status = 'ready'
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    await wrapper.get('[data-agent-id="codex-main"] button').trigger('click')

    expect(wrapper.get('[data-agent-details-name]').text()).toBe('Codex')
    expect(wrapper.findAll('[role="tab"]')[0]?.attributes('aria-selected')).toBe('true')
  })

  it('keeps the selected monitor details when clearing provider activity', async () => {
    const stores = createAppStores({ agentStatusStreamFactory: null })
    const base = AGENT_FLEET_FIXTURE.agents[0]!
    const monitors = [
      { ...base, agent_id: 'qwen-monitor', provider: 'qwen', display_name: 'Qwen Code', icon_key: 'qwen' },
      { ...base, agent_id: 'workbuddy-monitor', provider: 'workbuddy', display_name: 'WorkBuddy', icon_key: 'workbuddy' },
    ].map(agent => ({
      ...agent, installed: false, configured: false, authenticated: false,
      availability: 'unavailable' as const, activity: 'unknown' as const,
      active_windows: 0, active_sessions: 0, active_runs: 0, active_subagents: 0,
      window_count_source: 'external_processes' as const, process_sources: null,
      capabilities: ['monitor_only', 'process_presence'],
    }))
    stores.agents.snapshot = { ...AGENT_FLEET_FIXTURE, agents: [...AGENT_FLEET_FIXTURE.agents, ...monitors] }
    stores.agents.status = 'ready'
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    await wrapper.get('[data-agent-id="qwen-monitor"] button').trigger('click')
    expect(wrapper.get('[data-agent-details-name]').text()).toBe('Qwen Code')
    await wrapper.get('[data-agent-id="workbuddy-monitor"] button').trigger('click')
    expect(wrapper.get('[data-agent-details-name]').text()).toBe('WorkBuddy')
    expect(wrapper.find('[data-reader-provider]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('passes bootstrap workspace and model catalog state to the empty composer', () => {
    const stores = createAppStores()
    stores.bootstrap.context.value = {
      schema_version: 1,
      service_version: '0.1.2',
      server_state: 'running',
      workspace: { selected: true, name: 'Orchester' },
    } satisfies BootstrapDto
    stores.bootstrap.status.value = 'ready'
    stores.models.catalog = MODEL_CATALOG_FIXTURE
    stores.models.status = 'ready'

    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })

    expect(wrapper.find('[data-rail-section="brand"]').exists()).toBe(false)
    expect(wrapper.get('[data-model-context-model]').text()).toContain('gpt-5.6')
  })

  it('connects the session rail, selected transcript, and inspector to application stores', async () => {
    const http = {
      get: vi.fn(async (path: string) => {
        if (path.startsWith('/sessions/')) return detail
        return { schema_version: 1, items: [summary], next_cursor: null }
      }),
    } as unknown as HttpClient
    const stores = createAppStores({ http })
    stores.bootstrap.context.value = {
      schema_version: 1,
      service_version: '0.1.2',
      server_state: 'running',
      workspace: { selected: true, name: 'Orchester' },
    } satisfies BootstrapDto
    stores.bootstrap.status.value = 'ready'
    stores.sessions.items.value = [summary]
    stores.sessions.status.value = 'ready'

    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })
    await wrapper.get('[data-session-id]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-pane="sessions"]').text()).toContain(summary.title)
    expect(wrapper.get('[data-session-transcript]').text()).toContain(detail.final_text)
    expect(wrapper.find('[data-pane="inspector"]').exists()).toBe(true)
  })

  it('projects active run file changes into the inspector changes tab', async () => {
    const stores = createAppStores()
    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })
    const first = fileChangeEvent(1, 'src/app.ts', 'add')
    const latest = fileChangeEvent(2, 'src/app.ts', 'update')

    stores.run.applyEvent(first)
    stores.run.applyEvent(latest)
    await nextTick()
    await wrapper.get('[data-thread-action="panel"]').trigger('click')
    const reviewTab = wrapper.findAll('[role="tab"]').find((tab) => tab.text() === 'Review')
    expect(reviewTab).toBeDefined()
    await reviewTab!.trigger('click')

    expect(wrapper.get('[data-change-path="src/app.ts"]').text()).toContain('Modified')
    expect(wrapper.get('[data-change-path="src/app.ts"]').text()).toContain('2 events')
  })

  it('sends the model chosen in the composer to the runtime', async () => {
    const chosen = { ...MODEL_CATALOG_FIXTURE, selected_provider: 'openai' }
    const http = {
      get: vi.fn(async (path: string) =>
        path === '/models' ? MODEL_CATALOG_FIXTURE : {},
      ),
      put: vi.fn(async () => chosen),
    } as unknown as HttpClient
    const stores = createAppStores({ http })
    stores.bootstrap.context.value = {
      schema_version: 1,
      service_version: '0.1.2',
      server_state: 'running',
      workspace: { selected: true, name: 'Orchester' },
    } satisfies BootstrapDto
    stores.bootstrap.status.value = 'ready'
    stores.models.catalog = MODEL_CATALOG_FIXTURE
    stores.models.status = 'ready'

    const wrapper = mount(WorkspaceView, { global: { plugins: [stores] } })
    await wrapper.get('[data-model-picker] [aria-haspopup="menu"]').trigger('click')
    await nextTick()
    const modelSection = document.querySelector<HTMLButtonElement>('[data-model-section="models"]')!
    modelSection.click()
    await nextTick()
    document.querySelector<HTMLButtonElement>('[data-model-choice="provider:openai"]')!.click()
    await flushPromises()

    // The chain the reader's click travels: the picker reports the intent, the
    // panel and the view forward it, and the store asks the runtime - which is
    // what makes the control a control rather than a readout.
    expect(http.put).toHaveBeenCalledWith('/models/selection', {
      provider: 'openai',
      effort: 'high',
    })
    expect(stores.models.catalog?.selected_provider).toBe('openai')
  })
})

function fileChangeEvent(
  sequence: number,
  path: string,
  kind: 'add' | 'update' | 'delete',
): UiEventEnvelope {
  return {
    schema_version: UI_SCHEMA_VERSION,
    event_id: eventId(`event-${sequence}`),
    run_id: runId('run-changes'),
    sequence,
    occurred_at: `2026-08-21T00:00:0${sequence}Z`,
    kind: { type: 'file_change', path, kind },
  }
}
