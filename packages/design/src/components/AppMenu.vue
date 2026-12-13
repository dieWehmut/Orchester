<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { Check } from '@lucide/vue'

import type { AppMenuItem } from './form-types'

let nextMenuId = 0

const props = withDefaults(
  defineProps<{
    label: string
    items: readonly AppMenuItem[]
    open?: boolean
    id?: string
    align?: 'start' | 'end'
    /** Which way the list opens. A menu at the foot of a column opens upward. */
    placement?: 'top' | 'bottom'
  }>(),
  {
    open: false,
    align: 'start',
    placement: 'bottom',
  },
)

const emit = defineEmits<{
  'update:open': [value: boolean]
  select: [id: string]
}>()

const root = ref<HTMLElement | null>(null)
const trigger = ref<HTMLButtonElement | null>(null)
const menu = ref<HTMLElement | null>(null)
const openState = ref(props.open)
const generatedMenuId = 'app-menu-' + ++nextMenuId
const menuId = computed(() => (props.id ? props.id + '-menu' : generatedMenuId))

function enabledItems(): HTMLButtonElement[] {
  return Array.from(
    menu.value?.querySelectorAll<HTMLButtonElement>(
      '[role="menuitem"], [role="menuitemradio"]',
    ) ?? [],
  ).filter((item) => !item.disabled)
}

/**
 * How an item announces itself.
 *
 * A menu of actions and a menu of choices are different roles, and only the
 * second carries the state: `aria-checked` is written as an attribute map
 * rather than bound, because an item that does not choose has no such attribute
 * at all rather than an undefined one.
 */
function itemAttributes(item: AppMenuItem): Record<string, string> {
  const attributes: Record<string, string> = {
    role: item.checked === undefined ? 'menuitem' : 'menuitemradio',
  }
  if (item.checked !== undefined) attributes['aria-checked'] = String(item.checked)
  return attributes
}

function focusFirstItem() {
  void nextTick(() => {
    enabledItems()[0]?.focus()
  })
}

function focusTrigger() {
  const surface = menu.value
  void nextTick(() => {
    const active = document.activeElement
    if (active && active !== document.body && active !== surface && !surface?.contains(active)) {
      return
    }
    trigger.value?.focus()
  })
}

function onDocumentPointerdown(event: PointerEvent) {
  const target = event.target
  if (target instanceof Node && !root.value?.contains(target)) {
    setOpen(false)
  }
}

function syncDocumentListener(value: boolean) {
  if (value) {
    document.addEventListener('pointerdown', onDocumentPointerdown)
  } else {
    document.removeEventListener('pointerdown', onDocumentPointerdown)
  }
}

function setOpen(value: boolean, announce = true) {
  if (openState.value === value) {
    return
  }

  openState.value = value
  syncDocumentListener(value)
  if (announce) {
    emit('update:open', value)
  }

  if (value) {
    focusFirstItem()
  } else {
    focusTrigger()
  }
}

function toggle() {
  setOpen(!openState.value)
}

function onTriggerKeydown(event: KeyboardEvent) {
  if (event.key === 'ArrowDown' || event.key === 'Enter' || event.key === ' ') {
    event.preventDefault()
    if (!openState.value) {
      setOpen(true)
    } else {
      focusFirstItem()
    }
  } else if (event.key === 'Escape' && openState.value) {
    event.preventDefault()
    setOpen(false)
  }
}

function onMenuKeydown(event: KeyboardEvent) {
  const items = enabledItems()
  if (items.length === 0) {
    return
  }

  const currentIndex = items.indexOf(document.activeElement as HTMLButtonElement)
  let nextIndex = currentIndex

  if (event.key === 'ArrowDown') {
    nextIndex = currentIndex < 0 ? 0 : (currentIndex + 1) % items.length
  } else if (event.key === 'ArrowUp') {
    nextIndex = currentIndex < 0 ? items.length - 1 : (currentIndex - 1 + items.length) % items.length
  } else if (event.key === 'Home') {
    nextIndex = 0
  } else if (event.key === 'End') {
    nextIndex = items.length - 1
  } else if (event.key === 'Escape') {
    event.preventDefault()
    setOpen(false)
    return
  } else {
    return
  }

  event.preventDefault()
  items[nextIndex]?.focus()
}

function selectItem(item: AppMenuItem) {
  if (item.disabled === true) {
    return
  }

  setOpen(false)
  emit('select', item.id)
}

watch(
  () => props.open,
  (value) => {
    if (value === openState.value) {
      return
    }

    openState.value = value
    syncDocumentListener(value)
    if (value) {
      focusFirstItem()
    }
  },
)

onMounted(() => {
  syncDocumentListener(openState.value)
  if (openState.value) {
    focusFirstItem()
  }
})

onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onDocumentPointerdown)
})
</script>

<template>
  <div
    ref="root"
    class="app-menu"
    :class="['app-menu--' + align, 'app-menu--' + placement]"
  >
    <button
      ref="trigger"
      class="app-menu__trigger"
      type="button"
      aria-haspopup="menu"
      :aria-expanded="openState"
      :aria-controls="menuId"
      :aria-label="label"
      @click="toggle"
      @keydown="onTriggerKeydown"
    >
      <slot name="trigger">{{ label }}</slot>
    </button>

    <div
      v-if="openState"
      class="app-menu__surface"
      data-menu-surface
    >
      <!--
        The identity a menu belongs to, when the surface has one to show. It
        sits on the surface rather than inside the menu: `role="menu"` may hold
        items and separators and nothing else, and the account a menu acts on is
        already the trigger's accessible name, so the copy is drawn rather than
        announced twice.
      -->
      <div
        v-if="$slots.header"
        class="app-menu__header"
        data-menu-header
        aria-hidden="true"
      >
        <slot name="header" />
      </div>
      <div
        :id="menuId"
        ref="menu"
        class="app-menu__list"
        role="menu"
        :aria-label="label"
        @keydown="onMenuKeydown"
      >
        <button
          v-for="item in items"
          :key="item.id"
          class="app-menu__item"
          type="button"
          v-bind="itemAttributes(item)"
          tabindex="-1"
          :disabled="item.disabled === true"
          @click="selectItem(item)"
        >
          <!-- A menu that chooses has to say which one is in force: the check is
               the answer, and it is drawn rather than announced twice because
               `aria-checked` already carries it. -->
          <slot name="item" :item="item"><Check
            v-if="item.checked === true"
            class="app-menu__check"
            data-menu-check
            :size="13"
            aria-hidden="true"
          />
          <span v-else-if="item.checked === false" class="app-menu__check-space" aria-hidden="true" />
          <span class="app-menu__label">{{ item.label }}</span>
          <span v-if="item.hint" class="app-menu__hint" aria-hidden="true">{{ item.hint }}</span>
          </slot>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.app-menu {
  position: relative;
  display: inline-flex;
}

.app-menu__trigger {
  display: inline-flex;
  min-inline-size: var(--hit-target-min, 32px);
  min-block-size: max(var(--hit-target-min, 32px), var(--control-height-md, 2.25rem));
  align-items: center;
  justify-content: center;
  padding: 0 0.625rem;
  border: 1px solid var(--color-border-control);
  border-radius: var(--radius-sm);
  background: var(--color-bg-element);
  color: var(--color-text-primary);
  cursor: pointer;
  transition:
    background var(--transition-fast) var(--ease-out),
    border-color var(--transition-fast) var(--ease-out),
    color var(--transition-fast) var(--ease-out);
}

/* The trigger lifts under the pointer and keeps that lift while the menu is
   out, so the surface always has a visible owner. */
.app-menu__trigger:hover,
.app-menu__trigger[aria-expanded='true'] {
  border-color: var(--color-border-control-hover);
  background: var(--color-bg-elevated);
}

.app-menu__trigger:focus-visible,
.app-menu__item:focus-visible {
  /* The vocabulary this file used - `--color-border`, `--color-surface`,
     `--color-focus` - is not defined anywhere in the token file, so every one
     of these fell back to a hard-coded hex. They now speak the real roles. */
  outline: 2px solid var(--color-border-focus);
  outline-offset: 2px;
}

/* The list is a scroll container, so an outset ring on the first or last row
   would be clipped at its edge. The ring is drawn inward instead. */
.app-menu__item:focus-visible {
  outline-offset: -2px;
}

.app-menu__surface {
  position: absolute;
  z-index: var(--z-popover, 30);
  inset-block-start: calc(100% + 0.25rem);
  min-inline-size: 10rem;
  padding: 0.25rem;
  border: 1px solid var(--color-border-emphasis);
  border-radius: var(--radius-md);
  background: var(--color-bg-elevated);
  /* The elevation stroke rides on top of the border so the surface keeps a
     crisp hairline in the light theme, where a soft shadow alone reads faint. */
  box-shadow: var(--elevation-panel, var(--shadow-md));
  transform-origin: var(--app-menu-origin-y, top) var(--app-menu-origin-x, left);
  animation: app-menu-enter var(--transition-fast) var(--ease-enter-snappy);
}

.app-menu--end .app-menu__surface {
  inset-inline-end: 0;
  --app-menu-origin-x: right;
}

/* The surface is a popover, so the side it opens on is the caller's decision.
   The account row sits at the foot of the rail, and a list that opened
   downward there would be clipped by the window rather than shown. */
.app-menu--top .app-menu__surface {
  inset-block-start: auto;
  inset-block-end: calc(100% + 0.25rem);
  --app-menu-origin-y: bottom;
  --app-menu-enter-shift: 2px;
}

/* Arriving is a short settle from the trigger's edge: a few pixels of travel
   and a touch of scale, quick enough that the first row is readable the
   moment focus lands on it. The travel points away from the trigger in both
   directions. Leaving stays instant, because focus has already returned to
   the trigger and a lingering surface would read as still open. */
@keyframes app-menu-enter {
  from {
    opacity: 0;
    transform: translateY(var(--app-menu-enter-shift, -2px)) scale(0.98);
  }

  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}

/* A long list scrolls inside the surface instead of growing past the window.
   The scrollbar keeps the sheet's thin profile but tucks its thumb into the
   surface's own rounding. */
.app-menu__list {
  max-block-size: min(20rem, 60vh);
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-width: thin;
  scrollbar-color: var(--color-border-strong) transparent;
}

.app-menu__list::-webkit-scrollbar {
  width: var(--space-2);
}

.app-menu__list::-webkit-scrollbar-track {
  background: transparent;
}

.app-menu__list::-webkit-scrollbar-thumb {
  border: 2px solid transparent;
  border-radius: var(--radius-full);
  background: var(--color-border-strong);
  background-clip: padding-box;
}

.app-menu__list::-webkit-scrollbar-thumb:hover {
  background-color: var(--color-text-tertiary);
}

/* The header is part of the surface, so it carries no frame of its own: the
   rule under it is what separates the identity from the rows it acts on. */
.app-menu__header {
  display: grid;
  gap: 2px;
  margin-block-end: 0.25rem;
  padding: 0.375rem 0.625rem 0.5rem;
  border-block-end: 1px solid var(--color-border-base);
  color: var(--color-text-secondary);
}

.app-menu__item {
  display: flex;
  min-inline-size: var(--hit-target-min, 32px);
  inline-size: 100%;
  min-block-size: var(--hit-target-min, 32px);
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
  padding: 0.5rem 0.625rem;
  border: 0;
  border-radius: var(--radius-xs);
  background: transparent;
  color: var(--color-text-primary);
  text-align: start;
  cursor: pointer;
  transition:
    background var(--transition-fast) var(--ease-out),
    color var(--transition-fast) var(--ease-out);
}

.app-menu__label {
  min-inline-size: 0;
  flex: 1 1 auto;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* The check keeps its column whether or not it is drawn, so the labels of a
   choosing menu line up with each other rather than stepping in and out. */
.app-menu__check,
.app-menu__check-space {
  flex: 0 0 auto;
  inline-size: 13px;
  color: var(--color-accent);
}

.app-menu__check-space {
  display: inline-block;
}

/* The chord is a hint rather than part of the name, so it is drawn in the
   quieter role and keeps the label's own alignment. It is also bounded: a hint
   that can grow without limit - a provider's reason for being unreachable, for
   one - would push the label it belongs to off the row. */
.app-menu__hint {
  flex: 0 1 auto;
  max-inline-size: 14rem;
  overflow: hidden;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.app-menu__item:hover:not(:disabled),
.app-menu__item:focus-visible {
  background: var(--color-bg-element);
}

/* The press settles the row a pixel, a small physical answer that costs no
   paint of its own. */
.app-menu__item:active:not(:disabled) {
  transform: translateY(1px);
}

/* The row in force carries the accent quietly: a tinted ground and a heavier
   label, so the checked row is findable at a glance without the check being
   the only sign. Hover deepens the same tint instead of swapping paints, so
   the row keeps its identity under the pointer. */
.app-menu__item[aria-checked='true'] {
  background: var(--color-accent-muted);
  font-weight: var(--weight-medium);
}

.app-menu__item[aria-checked='true']:hover:not(:disabled),
.app-menu__item[aria-checked='true']:focus-visible {
  background: color-mix(in oklab, var(--color-accent) 20%, transparent);
}

.app-menu__item:disabled {
  color: var(--color-text-disabled);
  cursor: not-allowed;
  opacity: 0.6;
}
</style>
