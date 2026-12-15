<script setup lang="ts">
// Desktop uses the scoped Tauri command. On the web, only reveal the
// loopback frame after validating a message from the frame itself.
import { isTauri } from '@tauri-apps/api/core'
import NativePhonePairing from './NativePhonePairing.vue'
import { RotateCcw } from '@lucide/vue'
import { AppButton, InlineAlert } from '@orchester/design'
import { onBeforeUnmount, onMounted, ref } from 'vue'

import { useI18n } from '../../i18n'

const PAIRING_URL = 'http://127.0.0.1:7337/pairing?embed=1'
const PAIRING_ORIGIN = 'http://127.0.0.1:7337'
const READY_TIMEOUT_MS = 3000

const { t } = useI18n()
const native = isTauri()

const frame = ref<HTMLIFrameElement | null>(null)
const frameKey = ref(0)
const ready = ref(false)
const timedOut = ref(false)
let readyTimer: ReturnType<typeof setTimeout> | null = null

function clearReadyTimer(): void {
  if (readyTimer !== null) {
    clearTimeout(readyTimer)
    readyTimer = null
  }
}

function armReadyTimer(): void {
  clearReadyTimer()
  readyTimer = setTimeout(() => {
    readyTimer = null
    if (!ready.value) timedOut.value = true
  }, READY_TIMEOUT_MS)
}

/**
 * The handshake. Only the exact pairing origin, only the frame this component
 * mounted, and only the agreed message type count as the service answering;
 * anything else on the window's message bus is ignored.
 */
function onMessage(event: MessageEvent): void {
  if (event.origin !== PAIRING_ORIGIN) return
  const frameWindow = frame.value?.contentWindow
  if (!frameWindow || event.source !== frameWindow) return
  const data: unknown = event.data
  if (typeof data !== 'object' || data === null) return
  if ((data as { type?: unknown }).type !== 'orchester-pairing-ready') return
  ready.value = true
  timedOut.value = false
  clearReadyTimer()
}

function reload(): void {
  ready.value = false
  timedOut.value = false
  frameKey.value += 1
  armReadyTimer()
}

onMounted(() => {
  if (native) return
  window.addEventListener('message', onMessage)
  armReadyTimer()
})

onBeforeUnmount(() => {
  clearReadyTimer()
  window.removeEventListener('message', onMessage)
})
</script>

<template>
  <div class="phone-pairing" data-phone-pairing>
    <NativePhonePairing v-if="native" />
    <template v-else>
      <InlineAlert v-if="timedOut" tone="warning" data-pairing-timeout>
        <p class="phone-pairing__timeout-copy">{{ t('settings.pairing.missing') }}</p>
        <AppButton variant="secondary" size="sm" data-pairing-reload @click="reload">
          <RotateCcw :size="14" aria-hidden="true" />
          {{ t('settings.pairing.reload') }}
        </AppButton>
        <a href="http://127.0.0.1:7337/pairing" rel="noopener noreferrer" target="_blank">{{ t('settings.pairing.browser') }}</a>
      </InlineAlert>

      <p v-if="!ready && !timedOut" class="phone-pairing__waiting" role="status" data-pairing-waiting>
        {{ t('settings.pairing.waiting') }}
      </p>

      <iframe
        v-show="ready"
        :key="frameKey"
        ref="frame"
        class="phone-pairing__frame"
        data-pairing-frame
        :src="PAIRING_URL"
        :title="t('settings.pairing.frameTitle')"
      />
    </template>
  </div>
</template>

<style scoped>
.phone-pairing {
  display: grid;
  gap: var(--space-3);
  min-inline-size: 0;
}

.phone-pairing__timeout-copy {
  margin: 0 0 var(--space-2);
}

.phone-pairing__waiting {
  margin: 0;
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
}

/* The frame keeps a fixed seat in the panel and scrolls its own content, so
   a long pairing flow cannot stretch the settings page. The border and
   background ride the theme tokens and stay seated in both schemes. */
.phone-pairing__frame {
  display: block;
  inline-size: 100%;
  block-size: 460px;
  border: 1px solid var(--color-border-default);
  border-radius: var(--radius-md);
  background: var(--color-surface-base);
}

@media (max-width: 900px) {
  .phone-pairing__frame {
    block-size: min(460px, 70vh);
  }
}
</style>
