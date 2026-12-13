<script setup lang="ts">
import { Check, ChevronDown, ExternalLink, X } from '@lucide/vue'
import { computed, nextTick, onBeforeUnmount, ref, useId } from 'vue'
import { useI18n } from '../../i18n'
import { useAppStores } from '../../stores/app'

type Model = {
  provider: 'openai' | 'orchester'
  model: string
  label: string
  detail: string
  available: boolean
}
const { http } = useAppStores()
const { t } = useI18n()
const endpoint = '/models/chatgpt/chooser'
const trigger = ref<HTMLButtonElement>()
const panel = ref<HTMLElement>()
const id = useId()
const style = ref({})
const open = ref(false)
const loading = ref(true)
const pending = ref(false)
const message = ref('')
const selected = ref('')
const models = ref<Model[]>([])
const key = (m: Model) => m.provider + '/' + m.model
const choice = computed(() => models.value.find(m => key(m) === selected.value && m.available))
const groups = computed(() => [
  { label: t('settings.sharing.customGroup'), rows: models.value.filter(m => m.provider === 'orchester') },
  { label: t('settings.sharing.officialGroup'), rows: models.value.filter(m => m.provider === 'openai') },
])
let generation = 0
let timer: number | undefined
let request: AbortController | undefined

async function refresh(epoch: number) {
  try {
    if (pending.value || document.hidden) return
    request = new AbortController()
    const reply = await http.post<{ models: Model[] }>(endpoint, { op: 'picker' }, { signal: request.signal })
    if (epoch !== generation) return
    if (!Array.isArray(reply.models)) throw new Error('Invalid picker reply')
    models.value = reply.models
    if (selected.value && !choice.value) {
      selected.value = ''
      message.value = t('settings.sharing.changed')
    } else if (!pending.value && message.value === t('settings.sharing.loadFailed')) {
      message.value = ''
    }
  } catch {
    if (epoch !== generation) return
    models.value = []
    selected.value = ''
    message.value = t('settings.sharing.loadFailed')
  } finally {
    if (epoch === generation) {
      loading.value = false
      timer = window.setTimeout(() => refresh(epoch), 2000)
    }
  }
}

function measure() {
  const rect = trigger.value?.getBoundingClientRect()
  if (!rect) return
  const width = Math.min(344, window.innerWidth - 16)
  const height = window.innerHeight
  const above = rect.top >= height - rect.bottom
  const inset = above ? height - rect.top : rect.bottom
  style.value = {
    left: Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 8)) + 'px',
    width: width + 'px', maxHeight: Math.min(514, height - inset - 16) + 'px',
    [above ? 'bottom' : 'top']: inset + 8 + 'px',
  }
}

function dismiss(event: Event) {
  const target = event.target as Node
  if (!panel.value?.contains(target) && !trigger.value?.contains(target) && !pending.value) close()
}

function close(restore = false) {
  generation++
  open.value = false
  window.clearTimeout(timer)
  request?.abort()
  document.removeEventListener('pointerdown', dismiss, true)
  document.removeEventListener('focusin', dismiss)
  window.removeEventListener('resize', measure)
  if (restore) trigger.value?.focus()
}

async function toggle() {
  if (open.value) return close(true)
  open.value = loading.value = true
  message.value = selected.value = ''
  models.value = []
  measure()
  document.addEventListener('pointerdown', dismiss, true)
  document.addEventListener('focusin', dismiss)
  window.addEventListener('resize', measure)
  void refresh(++generation)
  await nextTick()
  panel.value?.focus()
}

function move(event: KeyboardEvent) {
  const options = Array.from(panel.value?.querySelectorAll<HTMLButtonElement>('[data-choice]:enabled') ?? [])
  if (!options.length) return
  const i = options.findIndex(o => o === document.activeElement)
  const first = event.key === 'ArrowDown'
  const index = i < 0 ? (first ? 0 : options.length - 1) : (i + (first ? 1 : -1) + options.length) % options.length
  options[index]?.focus()
}

async function launch() {
  if (!choice.value || pending.value) return
  const { provider, model } = choice.value
  pending.value = true
  message.value = ''
  // Never retry this action. A lost response may still have created a thread.
  try {
    const reply = await http.post<{ opened?: boolean; error?: string }>(endpoint, { op: 'open_chat', provider, model })
    if (reply.opened) close(true)
    else if (reply.error === 'stale_selection') {
      selected.value = ''
      message.value = t('settings.sharing.changed')
    } else message.value = t('settings.sharing.openFailed')
  } catch {
    message.value = t('settings.sharing.openFailed')
  } finally {
    pending.value = false
  }
}
onBeforeUnmount(() => close())
</script>

<template>
  <button ref="trigger" type="button" class="chat-trigger" data-codex-chooser
    :disabled="pending && !open" aria-haspopup="dialog" :aria-expanded="open" :aria-controls="id"
    :title="t('settings.sharing.newChat')" @click="toggle">
    {{ t('settings.sharing.chooser') }} <ChevronDown :size="13" aria-hidden="true" />
  </button>
  <Teleport to="body">
    <section v-if="open" :id="id" ref="panel" :style="style" role="dialog" class="chat-chooser"
      tabindex="-1" :aria-label="t('run.selectModel')" :aria-busy="pending"
      @keydown.esc.stop.prevent="close(true)" @keydown.down.prevent="move" @keydown.up.prevent="move">
      <header>
        <span>{{ t('run.selectModel') }}</span>
        <button type="button" :aria-label="t('settings.sharing.close')" @click="close(true)">
          <X :size="16" aria-hidden="true" />
        </button>
      </header>
      <div class="choices">
        <p v-if="loading" role="status">{{ t('run.modelLoading') }}</p>
        <template v-else>
          <div v-for="group in groups" :key="group.label" role="group" :aria-label="group.label">
            <h3>{{ group.label }}</h3>
            <p v-if="!group.rows.length">{{ group === groups[0] ? t('settings.sharing.noCustom') : t('settings.sharing.noOfficial') }}</p>
            <button v-for="m in group.rows" :key="key(m)" type="button" :data-choice="key(m)"
              :aria-pressed="selected === key(m)" :disabled="!m.available || pending"
              :title="m.detail" @click="selected = key(m); message = ''">
              <span>{{ m.label }}<small v-if="m.provider === 'orchester'">{{ m.detail }}</small></span>
              <small v-if="!m.available">{{ t('settings.sharing.notReady') }}</small>
              <Check v-else-if="selected === key(m)" :size="17" aria-hidden="true" />
            </button>
          </div>
        </template>
      </div>
      <footer>
        <p v-if="message" role="alert">{{ message }}</p>
        <p v-else>{{ t('settings.sharing.scope') }}</p>
        <button type="button" data-launch :disabled="pending || !choice" @click="launch">
          {{ pending ? t('settings.sharing.opening') : t('settings.sharing.newChat') }}
          <ExternalLink :size="14" aria-hidden="true" />
        </button>
      </footer>
    </section>
  </Teleport>
</template>

<style scoped>
.chat-trigger, .chat-chooser button {
  display: flex; gap: 6px; align-items: center; border: 0; border-radius: 10px;
  font: inherit; background: transparent; color: inherit; cursor: pointer; padding: 5px 8px;
}
.chat-trigger { flex: none; border-radius: 20px; }
.chat-trigger:hover, .chat-trigger[aria-expanded=true], .chat-chooser button:enabled:hover,
.chat-chooser button[aria-pressed=true] { background: color-mix(in srgb, var(--color-text-primary) 8%, transparent); }
.chat-chooser {
  position: fixed; z-index: var(--z-popover, 30); display: flex; flex-direction: column; padding: 6px;
  background: var(--model-menu-bg, var(--color-bg-elevated)); color: var(--color-text-primary);
  border: 1px solid var(--color-border-base); border-radius: 16px; box-sizing: border-box;
  box-shadow: 0 8px 28px #0002; outline: none; font: 15px/1.4 var(--font-body); overflow: auto;
}
.chat-trigger:focus-visible, .chat-chooser button:focus-visible { outline: 2px solid var(--color-border-focus); outline-offset: -2px; }
header { display: flex; align-items: center; justify-content: space-between; padding: 3px 3px 3px 12px; color: var(--color-text-secondary); }
.choices { overflow: auto; overscroll-behavior: contain; scrollbar-width: thin; min-height: 64px; }
h3 { margin: 8px 12px 4px; font-size: 13px; font-weight: 600; color: var(--color-text-secondary); }
.choices button { justify-content: space-between; width: 100%; min-height: 38px; padding: 7px 12px; text-align: start; }
.choices span { min-width: 0; overflow-wrap: anywhere; }
.choices svg { flex: none; }
.choices > div + div, footer { border-top: 1px solid var(--color-border-base); margin-top: 6px; }
small, p { display: block; font-size: 12px; color: var(--color-text-secondary); }
p { margin: 6px 12px 10px; }
footer { padding: 4px; }
footer p { margin-inline: 8px; }
.chat-chooser footer button { width: 100%; justify-content: center; font-size: 14px; font-weight: 500; min-height: 36px; }
.chat-chooser footer button:enabled { background: var(--color-text-primary); color: var(--color-bg-elevated); }
.chat-chooser footer button:enabled:hover { opacity: .88; }
.chat-chooser button:disabled { opacity: .5; cursor: default; }
</style>
