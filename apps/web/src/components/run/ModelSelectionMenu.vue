<script setup lang="ts">
import { Check, ChevronLeft, ChevronRight } from '@lucide/vue'
import { nextTick, onBeforeUnmount, onMounted, ref, useId } from 'vue'
import { useI18n } from '../../i18n'
import type { ModelMenuChoice, ModelMenuGroup } from './model-menu'

const props = defineProps<{
  label: string
  model: string
  effort: string
  groups: ModelMenuGroup[]
  efforts: ModelMenuChoice[]
  stale: boolean
}>()
const emit = defineEmits<{ select: [id: string] }>()
const { t } = useI18n()
type Panel = 'models' | 'efforts'
const id = `model-menu-${useId()}`
const trigger = ref<HTMLButtonElement | null>(null)
const root = ref<HTMLElement | null>(null)
const child = ref<HTMLElement | null>(null)
const open = ref(false)
const panel = ref<Panel | null>(null)
const compact = ref(false)
interface SurfaceStyle {
  left: string
  width: string
  maxHeight: string
  top: string
  bottom: string
}
const rootStyle = ref<SurfaceStyle>({ left: '8px', width: '284px', maxHeight: '400px', top: 'auto', bottom: '8px' })
const childStyle = ref<SurfaceStyle>({ left: '8px', width: '484px', maxHeight: '400px', top: 'auto', bottom: '8px' })
let observer: ResizeObserver | undefined

function measure(): void {
  if (!open.value || !trigger.value) return
  const box = trigger.value.getBoundingClientRect()
  const viewport = document.documentElement.clientWidth || window.innerWidth
  const margin = 8
  const gap = 8
  const width = Math.min(284, viewport - margin * 2)
  const left = Math.max(margin, Math.min(box.right - width, viewport - width - margin))
  // Prefer opening above the composer, but fall below it when the space above
  // is too short to hold a useful list (small or landscape viewports).
  const above = box.top - gap - margin
  const below = window.innerHeight - box.bottom - gap - margin
  const placeBelow = above < 180 && below > above
  const height = Math.max(96, Math.min(520, placeBelow ? below : above))
  const top = placeBelow ? `${Math.max(margin, Math.min(box.bottom + gap, window.innerHeight - margin - height))}px` : 'auto'
  const bottom = placeBelow ? 'auto' : `${Math.max(margin, window.innerHeight - box.top + gap)}px`
  const desired = panel.value === 'efforts' ? 240 : 484
  const before = left - 16
  const after = viewport - left - width - 16
  const minimum = panel.value === 'efforts' ? 200 : 300
  compact.value = Math.max(before, after) < minimum
  const childWidth = compact.value ? Math.min(desired, viewport - margin * 2) : Math.min(desired, before >= minimum ? before : after)
  const childLeft = compact.value
    ? Math.max(margin, Math.min(box.right - childWidth, viewport - childWidth - margin))
    : before >= minimum ? left - childWidth - gap : left + width + gap
  rootStyle.value = { left: `${left}px`, width: `${width}px`, maxHeight: `${height}px`, top, bottom }
  childStyle.value = { left: `${childLeft}px`, width: `${childWidth}px`, maxHeight: `${height}px`, top, bottom }
}

function buttons(surface: HTMLElement | null): HTMLButtonElement[] {
  return Array.from(surface?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])
}

async function show(fromEnd = false): Promise<void> {
  open.value = true
  panel.value = null
  measure()
  await nextTick()
  if (!open.value) return
  const enabled = buttons(root.value)
  ;(fromEnd ? enabled[enabled.length - 1] : enabled[0])?.focus()
}

function close(restore = false): void {
  open.value = false
  panel.value = null
  if (restore) trigger.value?.focus()
}

async function showPanel(value: Panel, focus = true): Promise<void> {
  panel.value = value
  measure()
  await nextTick()
  if (open.value && panel.value === value && focus) {
    const selected = child.value?.querySelector<HTMLButtonElement>('[aria-checked="true"]:not(:disabled)')
    ;(selected ?? buttons(child.value).find(button => !button.hasAttribute('data-model-back')))?.focus()
  }
}

async function back(): Promise<void> {
  const previous = panel.value
  panel.value = null
  await nextTick()
  root.value?.querySelector<HTMLButtonElement>(`[data-model-section="${previous}"]`)?.focus()
}

function choose(id: string): void {
  close(true)
  emit('select', id)
}

function onKeydown(event: KeyboardEvent, nested: boolean): void {
  if (event.key === 'Escape' || (nested && event.key === 'ArrowLeft')) {
    event.preventDefault()
    event.stopPropagation()
    if (panel.value) void back()
    else close(true)
    return
  }
  if (event.key === 'Tab') { close(true); return }
  if (!nested && event.key === 'ArrowRight') {
    const value = (document.activeElement as HTMLElement)?.dataset.modelSection as Panel | undefined
    if (value) { event.preventDefault(); void showPanel(value) }
    return
  }
  const enabled = buttons(nested ? child.value : root.value)
  const current = enabled.indexOf(document.activeElement as HTMLButtonElement)
  let target: number
  if (event.key === 'ArrowDown') target = (current + 1) % enabled.length
  else if (event.key === 'ArrowUp') target = (current - 1 + enabled.length) % enabled.length
  else if (event.key === 'Home') target = 0
  else if (event.key === 'End') target = enabled.length - 1
  else return
  event.preventDefault()
  enabled[target]?.focus()
}

function outside(event: PointerEvent): void {
  if (event.target instanceof Node && !trigger.value?.contains(event.target) && !root.value?.contains(event.target) && !child.value?.contains(event.target)) close()
}

onMounted(() => {
  document.addEventListener('pointerdown', outside)
  window.addEventListener('resize', measure)
  window.addEventListener('scroll', measure, true)
  if (typeof ResizeObserver !== 'undefined' && trigger.value) {
    observer = new ResizeObserver(measure)
    observer.observe(trigger.value)
  }
})
onBeforeUnmount(() => {
  observer?.disconnect()
  document.removeEventListener('pointerdown', outside)
  window.removeEventListener('resize', measure)
  window.removeEventListener('scroll', measure, true)
})
</script>

<template>
  <div class="model-selection" data-model-picker>
    <button ref="trigger" class="model-selection__trigger" type="button" aria-haspopup="menu"
      :aria-label="props.label" :aria-expanded="open" :aria-controls="id"
      @click="open ? close(true) : show()"
      @keydown.down.prevent="show()" @keydown.up.prevent="show(true)" @keydown.esc.prevent="close(true)">
      <slot :open="open" />
    </button>
    <Teleport to="body">
      <Transition name="model-selection-pop">
      <div v-if="open" v-show="!compact || !panel" :id="id" ref="root" class="model-selection__surface model-selection__root" :data-placement="rootStyle.top === 'auto' ? 'above' : 'below'"
        data-model-root role="menu" :aria-label="props.label" :style="rootStyle" @keydown="onKeydown($event, false)">
        <button v-for="section in (props.efforts.length ? ['models', 'efforts'] as const : ['models'] as const)" :key="section" type="button" role="menuitem" tabindex="-1"
          class="model-selection__row" :class="{ 'is-open': panel === section }" :data-model-section="section"
          aria-haspopup="menu" :aria-expanded="panel === section" :aria-controls="`${id}-${section}`"
          @click="showPanel(section)" @pointerenter="!compact && showPanel(section, false)">
          <span>{{ section === 'models' ? t('run.modelMenuLabel') : t('run.reasoningMenuLabel') }}</span>
          <span class="model-selection__value">{{ section === 'models' ? props.model : props.effort }}</span>
          <ChevronRight :size="16" aria-hidden="true" />
        </button>
      </div>
      </Transition>
      <Transition name="model-selection-pop">
      <div v-if="open && panel" :id="`${id}-${panel}`" ref="child" class="model-selection__surface model-selection__child" :data-placement="childStyle.top === 'auto' ? 'above' : 'below'"
        :data-model-submenu="panel" :data-compact="compact" role="menu" :aria-label="panel === 'models' ? t('run.modelMenuLabel') : t('run.reasoningMenuLabel')"
        :style="childStyle" @keydown="onKeydown($event, true)">
        <button v-if="compact" class="model-selection__row model-selection__back" data-model-back type="button" role="menuitem" tabindex="-1" @click="back">
          <ChevronLeft :size="16" aria-hidden="true" />{{ t('run.modelMenuBack') }}
        </button>
        <template v-if="panel === 'models'">
          <section v-for="group in props.groups" :key="group.id" class="model-selection__group" role="group" :aria-label="group.label">
            <h3 class="model-selection__heading" aria-hidden="true">{{ group.label }}</h3>
            <button v-for="choice in group.choices" :key="choice.id" class="model-selection__choice" type="button" role="menuitemradio"
              :data-model-choice="choice.id" :aria-checked="choice.checked" :disabled="choice.disabled === true" tabindex="-1"
              :title="[choice.label, choice.description].filter(Boolean).join(' — ')" @click="choose(choice.id)">
              <span class="model-selection__copy"><span class="model-selection__name">{{ choice.label }}</span>
                <span v-if="choice.description" class="model-selection__description">{{ choice.description }}</span></span>
              <Check v-if="choice.checked" class="model-selection__check" :size="16" aria-hidden="true" />
            </button>
          </section>
          <div class="model-selection__actions" role="group">
            <button class="model-selection__row" type="button" role="menuitem" tabindex="-1" @click="choose('configure:')">{{ t('run.modelSettings') }}</button>
            <button v-if="props.stale" class="model-selection__row" type="button" role="menuitem" tabindex="-1" @click="choose('retry:')">{{ t('run.retryModels') }}</button>
          </div>
        </template>
        <template v-else>
          <button v-for="choice in props.efforts" :key="choice.id" class="model-selection__choice" type="button" role="menuitemradio"
            :data-model-choice="choice.id" :aria-checked="choice.checked" tabindex="-1" @click="choose(choice.id)">
            <span class="model-selection__copy">{{ choice.label }}</span><Check v-if="choice.checked" class="model-selection__check" :size="16" aria-hidden="true" />
          </button>
        </template>
        <p class="model-selection__scope" role="none">{{ t('run.selectionScope') }}</p>
      </div>
      </Transition>
    </Teleport>
  </div>
</template>

<style scoped>
.model-selection { display: inline-flex; min-inline-size: 0; }
.model-selection__trigger { min-inline-size: 0; padding: 0; border: 0; border-radius: 16px; background: transparent; color: inherit; font: inherit; cursor: pointer; transition: background-color var(--transition-fast, 160ms) var(--ease-out, ease); }
.model-selection__trigger:hover { background: color-mix(in srgb, var(--color-text-primary) 6%, transparent); }
.model-selection__trigger[aria-expanded='true'] { background: color-mix(in srgb, var(--color-text-primary) 10%, transparent); }
.model-selection__trigger:focus-visible { outline: 2px solid var(--color-border-focus); outline-offset: 2px; }
.model-selection__surface { position: fixed; z-index: var(--z-popover, 30); box-sizing: border-box; overflow: auto; overscroll-behavior: contain; padding: calc(var(--space-1) * 1.5); border: 1px solid var(--color-border-base); border-radius: 14px; background: var(--model-menu-bg, var(--color-bg-elevated)); color: var(--color-text-primary); box-shadow: 0 1px 2px #00000014, 0 12px 32px #00000029; font: 14px/1.45 var(--font-body); scrollbar-width: thin; scrollbar-color: var(--color-border-base) transparent; }
:global([data-theme='dark']) .model-selection__surface { --model-menu-bg: #2c2c2e; }
.model-selection__row, .model-selection__choice { display: flex; align-items: center; gap: var(--space-2); inline-size: 100%; min-block-size: 40px; padding: calc(var(--space-1) * 2) calc(var(--space-1) * 2.5); border: 0; border-radius: 10px; background: transparent; color: inherit; text-align: start; font: inherit; cursor: pointer; transition: background-color var(--transition-fast, 160ms) var(--ease-out, ease), color var(--transition-fast, 160ms) var(--ease-out, ease); }
.model-selection__row:hover, .model-selection__row:focus-visible, .model-selection__row.is-open, .model-selection__choice:not(:disabled):hover, .model-selection__choice:not(:disabled):focus-visible { background: color-mix(in srgb, var(--color-text-primary) 7%, transparent); outline: none; }
.model-selection__row:active, .model-selection__choice:not(:disabled):active { background: color-mix(in srgb, var(--color-text-primary) 12%, transparent); }
.model-selection__row:focus-visible, .model-selection__choice:focus-visible { box-shadow: inset 0 0 0 1.5px var(--color-border-focus); }
.model-selection__row > svg, .model-selection__choice > svg { flex-shrink: 0; }
.model-selection__row > svg { color: var(--color-text-tertiary); }
.model-selection__row.is-open > svg { color: var(--color-text-secondary); }
.model-selection__value { flex: 1; min-inline-size: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; text-align: end; color: var(--color-text-tertiary); font-size: 13px; }
.model-selection__group + .model-selection__group { margin-block-start: calc(var(--space-1) * 3); }
.model-selection__heading { margin: calc(var(--space-1) * 1.5) calc(var(--space-1) * 2.5) var(--space-1); font-size: 12px; font-weight: var(--weight-medium); letter-spacing: .02em; color: var(--color-text-tertiary); }
.model-selection__copy { flex: 1; min-inline-size: 0; }
.model-selection__name, .model-selection__description { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.model-selection__name { font-weight: var(--weight-medium); }
.model-selection__description { margin-block-start: calc(var(--space-1) * 0.5); font-size: 12.5px; line-height: 1.35; color: var(--color-text-tertiary); }
.model-selection__choice[aria-checked='true'] { background: var(--color-accent-muted, color-mix(in srgb, var(--color-text-primary) 7%, transparent)); }
.model-selection__choice[aria-checked='true']:hover, .model-selection__choice[aria-checked='true']:focus-visible { background: color-mix(in srgb, var(--color-accent, var(--color-text-primary)) 20%, transparent); }
.model-selection__choice[aria-checked='true'] .model-selection__name { color: var(--color-text-primary); }
.model-selection__check { color: var(--color-accent, var(--color-text-primary)); }
.model-selection__choice:disabled { cursor: default; opacity: .55; background: transparent; }
.model-selection__actions { margin-block-start: var(--space-2); padding-block-start: var(--space-1); border-block-start: 1px solid var(--color-border-base); font-size: 13px; color: var(--color-text-secondary); }
.model-selection__actions .model-selection__row { min-block-size: 34px; padding-block: calc(var(--space-1) * 1.5); }
.model-selection__scope { margin: calc(var(--space-1) * 1.5) calc(var(--space-1) * 2.5) calc(var(--space-1) * 0.75); color: var(--color-text-tertiary); font-size: 11px; }
.model-selection__back { margin-block-end: var(--space-1); color: var(--color-text-secondary); }

/* The surface fades and slides a few pixels towards the trigger as it opens.
   The design tokens collapse these durations when the reader prefers reduced
   motion, which leaves an almost instant fade with no travel to follow. */
.model-selection-pop-enter-active { transition: opacity var(--transition-fast, 160ms) var(--ease-out, ease), transform var(--transition-fast, 160ms) var(--ease-out, ease); }
.model-selection-pop-leave-active { transition: opacity var(--transition-fast, 160ms) var(--ease-in-out, ease), transform var(--transition-fast, 160ms) var(--ease-in-out, ease); pointer-events: none; }
.model-selection-pop-enter-from, .model-selection-pop-leave-to { opacity: 0; transform: translateY(4px); }
.model-selection__surface[data-placement='below'].model-selection-pop-enter-from,
.model-selection__surface[data-placement='below'].model-selection-pop-leave-to { transform: translateY(-4px); }

/* On a phone the rows keep a comfortable touch height and long descriptions
   wrap instead of clipping to an unreadable ellipsis. */
@media (max-width: 480px) {
  .model-selection__row, .model-selection__choice { min-block-size: 44px; }
  .model-selection__description { white-space: normal; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; }
  .model-selection__value { max-inline-size: 45%; }
}
</style>
