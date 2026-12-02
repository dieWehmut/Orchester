<script setup lang="ts">
import { ChevronRight } from '@lucide/vue'
import { AppBadge } from '@orchester/design'
import { computed, ref, watch } from 'vue'

import { useI18n, type MessageKey } from '../../../i18n'
import { AGENT_FLEET_PAGE_SIZE, type AgentFleetGroup } from '../fleet-groups'
import { agentCountMessageKey, agentCountValue, agentFleetCountKey } from '../agent-presenter'
import AgentFleetRow from './AgentFleetRow.vue'

const props = withDefaults(
  defineProps<{
    group: AgentFleetGroup
    selectedAgentId?: string | null
    compact?: boolean
  }>(),
  { selectedAgentId: null, compact: false },
)

defineEmits<{
  select: [agentId: string]
}>()

const { t } = useI18n()
const titleId = computed(() => `agent-fleet-group-${props.group.key}`)
const contentId = computed(() => `agent-fleet-group-${props.group.key}-content`)
const titleKey = computed<MessageKey>(() => `agents.groups.${props.group.key}`)
const agentCountLabel = computed(
  () => `${props.group.agents.length} ${t('agents.groupCountLabel')}`,
)
const windowValue = computed(() => agentCountValue({ count: props.group.activeWindows, quality: props.group.activeWindowQuality }, t))
const countKey = computed(() => agentFleetCountKey(props.group.agents))
const countUnit = computed(() => t(agentCountMessageKey(countKey.value, props.group.activeWindows ?? 2)))
const windowLabel = computed(() => `${props.group.activeWindows === null ? t('agents.activity.unknown') : windowValue.value} ${countUnit.value}`)
const selectedIndex = computed(() => props.selectedAgentId
  ? props.group.agents.findIndex((agent) => agent.agent_id === props.selectedAgentId)
  : -1)

const expanded = ref(selectedIndex.value >= 0)
const visibleLimit = ref(Math.max(AGENT_FLEET_PAGE_SIZE, selectedIndex.value + 1))
const visibleCount = computed(() => Math.min(visibleLimit.value, props.group.agents.length))
const remainingCount = computed(() => props.group.agents.length - visibleCount.value)
const canShowMore = computed(() => props.group.agents.length > visibleLimit.value)
const canShowLess = computed(() => visibleCount.value > AGENT_FLEET_PAGE_SIZE)
const showMoreLabel = computed(() => t('agents.disclosure.showMore', { count: String(remainingCount.value) }))
const toggleLabel = computed(() => `${t(titleKey.value)}, ${agentCountLabel.value}`)

function revealSelection(): void {
  const index = selectedIndex.value
  if (index < 0) return
  expanded.value = true
  visibleLimit.value = Math.max(visibleLimit.value, AGENT_FLEET_PAGE_SIZE, index + 1)
}

watch(
  () => [props.selectedAgentId, selectedIndex.value] as const,
  revealSelection,
)

function toggleExpanded(): void {
  expanded.value = !expanded.value
}

function showMore(): void {
  visibleLimit.value += AGENT_FLEET_PAGE_SIZE
}

function showLess(): void {
  visibleLimit.value = Math.max(
    AGENT_FLEET_PAGE_SIZE,
    selectedIndex.value + 1,
    visibleLimit.value - AGENT_FLEET_PAGE_SIZE,
  )
}
</script>

<template>
  <section
    class="agent-fleet-group"
    :class="{ 'agent-fleet-group--compact': props.compact }"
    :data-agent-group="props.group.key"
    :data-agent-group-expanded="expanded"
    :aria-labelledby="titleId"
  >
    <header class="agent-fleet-group__header">
      <h3 :id="titleId">
        <button
          class="agent-fleet-group__toggle"
          data-agent-group-toggle
          type="button"
          :aria-expanded="expanded"
          :aria-controls="contentId"
          :aria-label="toggleLabel"
          @click="toggleExpanded"
        >
          <ChevronRight :size="14" aria-hidden="true" />
          <span>{{ t(titleKey) }}</span>
        </button>
      </h3>
      <span class="agent-fleet-group__meta">
        <AppBadge
          data-agent-group-count
          tone="neutral"
          mono
          :aria-label="agentCountLabel"
        >
          {{ props.group.agents.length }}
        </AppBadge>
        <AppBadge
          v-if="props.group.activeWindows === null || props.group.activeWindows > 0"
          data-agent-group-windows
          :data-agent-count-unit="countKey"
          tone="neutral"
          mono
          :aria-label="windowLabel"
        >
          {{ windowValue }} {{ countUnit }}
        </AppBadge>
      </span>
    </header>

    <div v-show="expanded" :id="contentId" data-agent-group-content>
      <ul class="agent-fleet-group__list">
        <li
          v-for="agent in props.group.agents.slice(0, visibleLimit)"
          :key="agent.agent_id"
          :data-agent-id="agent.agent_id"
          data-agent-visible
        >
          <AgentFleetRow
            :agent="agent"
            :selected="agent.agent_id === props.selectedAgentId"
            :compact="props.compact"
            @select="$emit('select', $event)"
          />
        </li>
      </ul>

      <div v-if="canShowMore || canShowLess" class="agent-fleet-group__controls">
        <button
          v-if="canShowMore"
          class="agent-fleet-group__control"
          data-agent-show-more
          type="button"
          @click="showMore"
        >
          {{ showMoreLabel }}
        </button>
        <button
          v-if="canShowLess"
          class="agent-fleet-group__control"
          data-agent-show-less
          type="button"
          @click="showLess"
        >
          {{ t('agents.disclosure.showLess') }}
        </button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.agent-fleet-group {
  display: grid;
  gap: var(--space-1);
}

.agent-fleet-group + .agent-fleet-group {
  padding-block-start: var(--space-2);
}

.agent-fleet-group__header,
.agent-fleet-group__meta {
  display: flex;
  align-items: center;
}

.agent-fleet-group__header {
  min-block-size: 1.5rem;
  justify-content: space-between;
  gap: var(--space-2);
  padding-inline: var(--space-2);
}

.agent-fleet-group__header h3 {
  min-inline-size: 0;
  margin: 0;
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-weight: var(--weight-medium);
}

.agent-fleet-group__toggle {
  display: inline-flex;
  max-inline-size: 100%;
  min-block-size: var(--hit-target-min, 32px);
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-1) 0;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: start;
  cursor: pointer;
}

.agent-fleet-group__toggle svg {
  flex: 0 0 auto;
  transition: transform var(--transition-fast) var(--ease-out);
}

.agent-fleet-group__toggle[aria-expanded='true'] svg {
  transform: rotate(90deg);
}

.agent-fleet-group__toggle:hover {
  color: var(--color-text-secondary);
}

.agent-fleet-group__toggle:focus-visible,
.agent-fleet-group__control:focus-visible {
  outline: 2px solid var(--color-border-focus);
  outline-offset: 2px;
}

.agent-fleet-group__meta {
  flex: 0 0 auto;
  justify-content: flex-end;
  gap: var(--space-1);
}

.agent-fleet-group__list {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

.agent-fleet-group__controls {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-2);
}

.agent-fleet-group__control {
  min-block-size: var(--hit-target-min, 32px);
  padding: 0 var(--space-2);
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-secondary);
  font: inherit;
  font-size: var(--text-xs);
  cursor: pointer;
}

.agent-fleet-group__control:hover {
  background: var(--workspace-hover, var(--color-bg-element));
  color: var(--color-text-primary);
}

.agent-fleet-group--compact + .agent-fleet-group {
  padding-block-start: var(--space-1);
}
</style>
