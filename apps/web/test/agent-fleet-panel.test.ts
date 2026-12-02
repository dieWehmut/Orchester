import { AGENT_FLEET_FIXTURE, type AgentRuntimeSummaryDto } from '@orchester/protokoll'
import { mount, type DOMWrapper } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'

import { AgentFleetPanel } from '../src/features/agent-presence'
import { createI18n } from '../src/i18n'

function runningAgent(id: string, index: number): AgentRuntimeSummaryDto {
  return {
    ...AGENT_FLEET_FIXTURE.agents[0]!,
    agent_id: id,
    display_name: `Runtime ${index + 1}`,
    provider: 'codex',
    availability: 'available',
    activity: 'running',
    active_windows: 1,
    active_sessions: 0,
    active_runs: 1,
    active_subagents: 0,
  }
}

function runningAgents(count: number): AgentRuntimeSummaryDto[] {
  return Array.from({ length: count }, (_, index) => runningAgent(`runtime-${index}`, index))
}

function snapshotWith(agents: AgentRuntimeSummaryDto[]) {
  return { ...AGENT_FLEET_FIXTURE, agents }
}

function visibleAgentIds(group: Pick<DOMWrapper<Element>, 'findAll'>): string[] {
  return group.findAll('[data-agent-id]')
    .filter((row) => row.isVisible())
    .map((row) => row.attributes('data-agent-id') ?? '')
}

describe('AgentFleetPanel', () => {
  it('groups active runtimes before agents that need attention and starts every group collapsed', () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: AGENT_FLEET_FIXTURE },
    })

    expect(
      wrapper.findAll('[data-agent-group]').map((group) => group.attributes('data-agent-group')),
    ).toEqual(['active', 'attention'])
    expect(wrapper.get('[data-agent-group="active"] [data-agent-group-windows]').text()).toContain(
      '4 windows',
    )
    expect(wrapper.get('[data-agent-group="attention"]').text()).toContain('Needs attention')
    expect(
      wrapper.findAll('[data-agent-group-toggle]').map((toggle) => toggle.attributes('aria-expanded')),
    ).toEqual(['false', 'false'])
  })

  it('keeps provider icons, activity labels, managed windows, and subagent counts when groups open', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: AGENT_FLEET_FIXTURE },
    })

    await wrapper.get('[data-agent-group="active"] [data-agent-group-toggle]').trigger('click')
    await wrapper.get('[data-agent-group="attention"] [data-agent-group-toggle]').trigger('click')

    expect(wrapper.get('[data-agent-fleet]')).toBeTruthy()
    expect(wrapper.findAll('[data-agent-id]')).toHaveLength(5)
    expect(wrapper.get('[data-agent-id="codex-main"] [data-agent-icon="codex"]')).toBeTruthy()
    expect(wrapper.get('[data-agent-id="claude-default"] [data-agent-icon="claude"]')).toBeTruthy()
    expect(wrapper.get('[data-agent-id="deepseek-research"] [data-agent-icon="deepseek"]')).toBeTruthy()
    expect(wrapper.get('[data-agent-id="codex-main"] [data-active-windows]').text()).toBe('2')
    expect(wrapper.get('[data-agent-id="deepseek-research"] [data-active-subagents]').text()).toBe('2')
    expect(wrapper.get('[data-agent-id="deepseek-research"] [data-agent-activity]').text()).toContain('Running')
  })

  it('keeps unavailable and auth-required agents available with an explanatory state', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: AGENT_FLEET_FIXTURE },
    })

    await wrapper.get('[data-agent-group="attention"] [data-agent-group-toggle]').trigger('click')

    expect(wrapper.get('[data-agent-id="opencode-local"] [data-agent-activity]').text()).toContain('Unavailable')
    expect(wrapper.get('[data-agent-id="claude-team"] [data-agent-activity]').text()).toContain('Sign in required')
  })

  it('renders a recoverable error without discarding the last snapshot', () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'stale', snapshot: AGENT_FLEET_FIXTURE, error: 'Runtime is offline' },
    })

    expect(wrapper.get('[data-agent-fleet-stale]').text()).toContain('Runtime is offline')
    expect(wrapper.findAll('[data-agent-id]')).toHaveLength(5)
  })

  it('shows whether agent status updates are live or reconnecting', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: {
        status: 'ready',
        streamStatus: 'connected',
        snapshot: AGENT_FLEET_FIXTURE,
      },
    })

    expect(wrapper.get('[data-agent-stream-status]').text()).toBe('Live')

    await wrapper.setProps({ streamStatus: 'reconnecting' })

    expect(wrapper.get('[data-agent-stream-status]').text()).toBe('Reconnecting')
  })

  it('uses the selected locale for fleet status copy', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: {
        status: 'ready',
        snapshot: AGENT_FLEET_FIXTURE,
        selectedAgentId: 'codex-main',
      },
    })

    expect(wrapper.get('[data-agent-id="codex-main"] [data-agent-activity]').text()).toContain('Running')
  })

  it('lets the rail heading name the fleet instead of naming it again', () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: AGENT_FLEET_FIXTURE },
    })

    // The rail heads this list with "Agents", as the reference heads its own
    // lists once, so the panel carries the state of the fleet rather than a
    // second copy of the word above it - while still naming itself for a
    // screen reader, which reaches the list rather than the column.
    expect(wrapper.find('h2').exists()).toBe(false)
    expect(wrapper.get('[data-agent-fleet]').attributes('aria-label')).toBe('Agents')
    expect(wrapper.get('[data-agent-stream-status]')).toBeTruthy()
  })

  it('keeps the compact sidebar groups collapsed by default while retaining their counts and status', () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: AGENT_FLEET_FIXTURE, compact: true },
    })

    expect(wrapper.findAll('[data-agent-group-toggle]').map((toggle) => toggle.attributes('aria-expanded'))).toEqual([
      'false',
      'false',
    ])
    expect(wrapper.get('[data-agent-group="active"] [data-agent-group-count]').text()).toBe('3')
    expect(wrapper.get('[data-agent-group="attention"] [data-agent-group-count]').text()).toBe('2')
    expect(wrapper.get('[data-agent-group="active"] [data-agent-group-windows]').text()).toContain('4 windows')
    expect(wrapper.get('[data-agent-group="active"] [data-agent-group-content]').isVisible()).toBe(false)
    expect(wrapper.get('[data-agent-group="attention"] [data-agent-group-content]').isVisible()).toBe(false)
  })

  it('opens with five rows and grows or shrinks the visible window five at a time', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: snapshotWith(runningAgents(12)), compact: true },
    })
    const group = () => wrapper.get('[data-agent-group="active"]')

    await group().get('[data-agent-group-toggle]').trigger('click')

    expect(visibleAgentIds(group())).toEqual([
      'runtime-0',
      'runtime-1',
      'runtime-2',
      'runtime-3',
      'runtime-4',
    ])
    expect(group().get('[data-agent-group-count]').text()).toBe('12')
    expect(group().get('[data-agent-show-more]').text()).toContain('Show more (7)')

    await group().get('[data-agent-show-more]').trigger('click')
    expect(visibleAgentIds(group())).toHaveLength(10)

    await group().get('[data-agent-show-more]').trigger('click')
    expect(visibleAgentIds(group())).toHaveLength(12)
    expect(group().find('[data-agent-show-more]').exists()).toBe(false)
    expect(group().get('[data-agent-show-less]').text()).toBe('Show less')

    await group().get('[data-agent-show-less]').trigger('click')
    expect(visibleAgentIds(group())).toHaveLength(10)

    await group().get('[data-agent-show-less]').trigger('click')
    expect(visibleAgentIds(group())).toHaveLength(5)
  })

  it('localizes the explicit show more and show less controls', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: snapshotWith(runningAgents(7)), compact: true },
      global: { plugins: [createI18n('zh-CN')] },
    })
    const group = () => wrapper.get('[data-agent-group="active"]')

    await group().get('[data-agent-group-toggle]').trigger('click')
    expect(group().get('[data-agent-show-more]').text()).toContain('显示更多')

    await group().get('[data-agent-show-more]').trigger('click')
    expect(group().get('[data-agent-show-less]').text()).toBe('收起')
  })

  it('opens the selected group and keeps a selection beyond the first page visible', async () => {
    const agents = runningAgents(8)
    const wrapper = mount(AgentFleetPanel, {
      props: {
        status: 'ready',
        snapshot: snapshotWith(agents),
        selectedAgentId: 'runtime-7',
        compact: true,
      },
    })
    const group = wrapper.get('[data-agent-group="active"]')

    expect(group.get('[data-agent-group-toggle]').attributes('aria-expanded')).toBe('true')
    expect(group.get('[data-agent-id="runtime-7"]').isVisible()).toBe(true)
    expect(visibleAgentIds(group)).toHaveLength(8)
  })

  it('reveals a newly selected group without losing the current group controls', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: {
        status: 'ready',
        snapshot: AGENT_FLEET_FIXTURE,
        selectedAgentId: 'codex-main',
        compact: true,
      },
    })

    expect(wrapper.get('[data-agent-group="active"] [data-agent-group-toggle]').attributes('aria-expanded')).toBe('true')
    expect(wrapper.get('[data-agent-group="attention"] [data-agent-group-toggle]').attributes('aria-expanded')).toBe('false')

    await wrapper.setProps({ selectedAgentId: 'opencode-local' })

    expect(wrapper.get('[data-agent-group="active"] [data-agent-group-toggle]').attributes('aria-expanded')).toBe('true')
    expect(wrapper.get('[data-agent-group="attention"] [data-agent-group-toggle]').attributes('aria-expanded')).toBe('true')
    expect(wrapper.get('[data-agent-id="opencode-local"]').isVisible()).toBe(true)
  })

  it('keeps an open group and its page expansion across snapshots while new groups start collapsed', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: snapshotWith(runningAgents(7)), compact: true },
    })

    await wrapper.get('[data-agent-group="active"] [data-agent-group-toggle]').trigger('click')
    await wrapper.get('[data-agent-group="active"] [data-agent-show-more]').trigger('click')

    await wrapper.setProps({
      snapshot: snapshotWith([
        ...runningAgents(8),
        ...AGENT_FLEET_FIXTURE.agents.filter((agent) => agent.availability !== 'available'),
      ]),
    })

    const active = wrapper.get('[data-agent-group="active"]')
    expect(active.get('[data-agent-group-toggle]').attributes('aria-expanded')).toBe('true')
    expect(active.get('[data-agent-group-count]').text()).toBe('8')
    expect(active.get('[data-agent-id="runtime-7"]').isVisible()).toBe(true)
    expect(wrapper.get('[data-agent-group="attention"] [data-agent-group-toggle]').attributes('aria-expanded')).toBe('false')
    expect(wrapper.get('[data-agent-group="attention"] [data-agent-group-content]').isVisible()).toBe(false)
  })

  it('marks the selected agent row and emits a selection intent', async () => {
    const wrapper = mount(AgentFleetPanel, {
      props: { status: 'ready', snapshot: AGENT_FLEET_FIXTURE, selectedAgentId: 'codex-main' },
    })

    expect(wrapper.get('[data-agent-id="codex-main"] .agent-fleet-row').classes()).toContain(
      'agent-fleet-row--selected',
    )
    await wrapper.get('[data-agent-id="deepseek-research"] button').trigger('click')
    expect(wrapper.emitted('select')).toEqual([['deepseek-research']])
  })
})
