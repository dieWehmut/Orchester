<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { Check, Copy, ExternalLink, Eye, EyeOff, QrCode, RefreshCw } from '@lucide/vue'
import { AppButton, AppSelect, InlineAlert } from '@orchester/design'
import { useI18n } from '../../i18n'

interface DeviceState {
  app: string
  port: number
  online: boolean
  used: boolean
  ips: string[]
  wifi: string[]
}
interface PairingCode {
  code: string
  expiresAt: number
  n: number
  cells: number[]
}
const { t } = useI18n()
const device = shallowRef<DeviceState>()
const ticket = shallowRef<PairingCode>()
const address = ref('')
const pending = ref(false)
const copied = ref(false)
const unavailable = ref(false)
const error = ref<'busy' | 'expired' | 'unavailable' | 'copyFailed' | 'used'>()
const now = ref(Date.now())
let epoch = 0
let refreshingEpoch: number | undefined
let timer: ReturnType<typeof setInterval> | undefined
let copyTimer: ReturnType<typeof setTimeout> | undefined
const addresses = computed(() => device.value?.ips.map(ip => ({
  value: ip, label: (device.value?.wifi.includes(ip) ? 'Wi-Fi  ·  ' : '') + ip + ':7337',
})) ?? [])
// A consumed code cannot be shown again, including after the phone service stops.
const canRenew = computed(() => device.value?.online || device.value?.used || error.value === 'used' || error.value === 'expired')
const remaining = computed(() => {
  const seconds = Math.max(0, Math.ceil(((ticket.value?.expiresAt ?? 0) - now.value) / 1000))
  return Math.floor(seconds / 60) + ':' + String(seconds % 60).padStart(2, '0')
})
const matrix = computed(() => {
  const value = ticket.value
  if (!value) return ''
  return value.cells.map(i => 'M' + (i % value.n + 4) + ' ' + (Math.floor(i / value.n) + 4) + 'h1v1h-1z').join('')
})
function conceal() {
  epoch++
  ticket.value = undefined
  copied.value = false
  pending.value = false
  error.value = undefined
  clearTimeout(copyTimer)
}
watch(address, conceal, { flush: 'sync' })
async function refresh() {
  // A poll that began before the panel was hidden must not block a fresh check on return.
  if (refreshingEpoch === epoch || pending.value || document.hidden) return
  const version = epoch
  refreshingEpoch = version
  try {
    const state = await invoke<DeviceState>('phone_pairing', { action: 'state' })
    if (version !== epoch) return
    if (state.app !== 'Orchester' || state.port !== 7337
      || typeof state.online !== 'boolean' || typeof state.used !== 'boolean'
      || !Array.isArray(state.ips) || !Array.isArray(state.wifi)
      || state.ips.some(ip => typeof ip !== 'string' || !ip)
      || state.wifi.some(ip => !state.ips.includes(ip))) throw Error()
    unavailable.value = false
    device.value = state
    if (!state.ips.includes(address.value)) address.value = state.ips[0] ?? ''
    if (ticket.value && (state.used || !state.online)) conceal()
    if (state.used) error.value = 'used'
    else if (error.value === 'used') error.value = undefined
  } catch {
    if (version === epoch) {
      conceal()
      device.value = undefined
      unavailable.value = true
    }
  } finally {
    if (refreshingEpoch === version) refreshingEpoch = undefined
  }
}
async function reveal(renew = false) {
  if (!address.value || pending.value) return
  if (ticket.value && !renew) return conceal()
  conceal()
  const version = epoch
  pending.value = true
  try {
    const next = await invoke<PairingCode>('phone_pairing', { action: renew ? 'renew' : 'show', address: address.value })
    if (epoch !== version || document.hidden) return
    now.value = Date.now()
    if (typeof next.code !== 'string' || !/^[0-9a-f]{12}$/.test(next.code) || !Number.isSafeInteger(next.expiresAt)
      || next.expiresAt <= now.value || next.expiresAt > now.value + 600000
      || !Number.isInteger(next.n) || next.n < 21 || next.n > 177 || !Array.isArray(next.cells)
      || !next.cells.length || next.cells.length > next.n ** 2
      || next.cells.some(i => !Number.isInteger(i) || i < 0 || i >= next.n ** 2)) throw Error()
    ticket.value = next
    if (device.value) device.value = { ...device.value, online: true, used: false }
  } catch (reason) {
    if (version === epoch) error.value = reason === 'expired' || reason === 'used' || reason === 'busy' ? reason : 'unavailable'
  } finally {
    if (version === epoch) pending.value = false
  }
}
async function copy() {
  if (!ticket.value) return
  const version = epoch
  try {
    await navigator.clipboard.writeText(ticket.value.code)
    if (epoch !== version) return
    if (error.value === 'copyFailed') error.value = undefined
    copied.value = true
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => { copied.value = false }, 1600)
  } catch {
    if (version === epoch) error.value = 'copyFailed'
  }
}
function openBrowser() {
  const version = epoch
  void invoke('phone_pairing', { action: 'browser' }).catch(() => {
    if (epoch === version) error.value = 'unavailable'
  })
}
function visibility() {
  if (document.hidden) conceal()
  else void refresh()
}
function keydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && (ticket.value || pending.value)) conceal()
}
onMounted(() => {
  void refresh()
  let tick = 0
  timer = setInterval(() => {
    now.value = Date.now()
    if (ticket.value && ticket.value.expiresAt <= now.value) {
      conceal()
      error.value = 'expired'
    }
    if (++tick % 5 === 0) void refresh()
  }, 1000)
  document.addEventListener('visibilitychange', visibility)
  document.addEventListener('keydown', keydown)
  window.addEventListener('pagehide', conceal)
})
onBeforeUnmount(() => {
  clearInterval(timer)
  document.removeEventListener('visibilitychange', visibility)
  document.removeEventListener('keydown', keydown)
  window.removeEventListener('pagehide', conceal)
  conceal()
})
</script>

<template>
  <section class="pair-device" data-pairing-native>
    <InlineAlert v-if="unavailable" tone="warning">
      <p>{{ t('settings.pairing.missing') }}</p>
      <AppButton variant="secondary" size="sm" @click="refresh">{{ t('settings.pairing.reload') }}</AppButton>
    </InlineAlert>
    <p v-else-if="!device" role="status">{{ t('settings.pairing.waiting') }}</p>
    <template v-else>
      <div class="pair-device__content">
        <div class="pair-device__fields">
          <div class="pair-device__heading">
            <strong>{{ t('settings.pairing.address') }}</strong>
            <span class="pair-device__state" :class="{ 'is-online': device.online }">
              {{ t(device.online ? 'settings.pairing.online' : 'settings.pairing.idle') }}
            </span>
          </div>
          <AppSelect v-if="addresses.length" v-model="address" :options="addresses" :disabled="pending" :aria-label="t('settings.pairing.address')" />
          <p v-else role="status">{{ t('settings.pairing.noNetwork') }}</p>
          <span class="pair-device__label">{{ t('settings.pairing.code') }}</span>
          <div class="pair-device__row">
            <output dir="ltr" data-local-code>{{ ticket?.code ?? '•••• •••• ••••' }}</output>
            <AppButton v-if="ticket" variant="ghost" size="sm" :aria-label="t('settings.pairing.copy')" @click="copy">
              <component :is="copied ? Check : Copy" :size="16" />
            </AppButton>
          </div>
          <div class="pair-device__row">
            <AppButton variant="primary" :disabled="pending || !address" data-reveal @click="reveal()">
              <span class="pair-device__action">
                <component :is="pending ? RefreshCw : ticket ? EyeOff : Eye" :class="{ spinning: pending }" :size="16" />
                {{ t(pending ? 'settings.pairing.starting' : ticket ? 'settings.pairing.hide' : device.online ? 'settings.pairing.show' : 'settings.pairing.start') }}
              </span>
            </AppButton>
            <AppButton v-if="canRenew" variant="secondary" :disabled="pending || !address" @click="reveal(true)">
              {{ t('settings.pairing.renew') }}
            </AppButton>
          </div>
        </div>
        <div class="pair-device__art" :class="{ 'has-code': !!ticket }">
          <svg v-if="ticket" role="img" :aria-label="t('settings.pairing.qr')" :viewBox="'0 0 ' + (ticket.n + 8) + ' ' + (ticket.n + 8)" shape-rendering="crispEdges">
            <path fill="#111820" :d="matrix" />
          </svg>
          <template v-else><QrCode :size="46" :stroke-width="1.45" /><span>{{ t('settings.pairing.scan') }}</span></template>
        </div>
      </div>
      <div class="pair-device__footer">
        <span v-if="error" role="alert">{{ t(`settings.pairing.${error}`) }}</span>
        <span v-else-if="ticket">{{ t('settings.pairing.expires', { remaining }) }}</span>
        <span v-else>{{ t('settings.pairing.help') }}</span>
        <AppButton variant="ghost" size="sm" @click="openBrowser">
          <span class="pair-device__action"><ExternalLink :size="14" />{{ t('settings.pairing.browser') }}</span>
        </AppButton>
      </div>
    </template>
  </section>
</template>

<style scoped>
.pair-device { border: 1px solid var(--color-border-default); border-radius: 18px; padding: clamp(16px, 3vw, 26px); color: var(--color-text-primary); container-type: inline-size; }
.pair-device__content { display: grid; grid-template-columns: minmax(0, 1fr) minmax(168px, 32%); align-items: center; gap: clamp(20px, 4vw, 44px); }
.pair-device__fields { display: grid; gap: 12px; min-width: 0; }
.pair-device__heading, .pair-device__row, .pair-device__footer { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
.pair-device__heading, .pair-device__footer { justify-content: space-between; }
.pair-device__action { display: inline-flex; align-items: center; vertical-align: middle; gap: 7px; }
.pair-device__action svg { flex-shrink: 0; }
.pair-device__label { margin-top: 4px; }
.pair-device__art, .pair-device__label, .pair-device__state, .pair-device__footer { color: var(--color-text-secondary); font-size: var(--text-sm, 13px); }
.pair-device__state { display: inline-flex; align-items: center; gap: 6px; }
.pair-device__state::before { content: ''; inline-size: 7px; block-size: 7px; border-radius: 50%; background: currentColor; }
.pair-device__state.is-online::before { background: #20a473; }
.pair-device__row output { font-family: Consolas, ui-monospace, monospace; font-weight: 600; font-size: clamp(17px, 4.2cqi, 25px); line-height: 32px; letter-spacing: .07em; user-select: all; overflow-wrap: anywhere; }
.pair-device__art { display: flex; justify-self: center; flex-direction: column; align-items: center; justify-content: center; gap: 14px; background: var(--color-surface-secondary); aspect-ratio: 1; width: 100%; max-width: 218px; text-align: center; border-radius: 16px; }
.pair-device__art.has-code { background: #fff; box-shadow: 0 0 0 1px var(--color-border-default); }
.pair-device__art svg[role='img'] { width: 100%; height: 100%; }
.pair-device__footer { border-top: 1px solid var(--color-border-default); margin-top: 20px; padding-top: 12px; }
.pair-device__footer [role='alert'] { color: var(--color-text-danger, var(--color-text-primary)); }
@container (max-width: 475px) { .pair-device__content { grid-template-columns: 1fr; } .pair-device__art:not(.has-code) { display: none; } }
@media (prefers-reduced-motion: no-preference) { .spinning { animation: pairing-spin 1.1s linear infinite; } @keyframes pairing-spin { to { transform: rotate(1turn); } } }
</style>
