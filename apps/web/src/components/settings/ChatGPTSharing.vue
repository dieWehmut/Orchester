<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { Trash2 } from '@lucide/vue'
import { AppButton, AppDialog, AppInput, AppSelect } from '@orchester/design'
import { HttpResponseError } from '../../api/http'
import { useI18n } from '../../i18n'
import { useAppStores } from '../../stores/app'

interface Model {
  id: string
  provider: string
  provider_name: string
  model: string
  display_name: string
  protocol: 'responses' | 'anthropic'
  destination: string
}
interface Grant {
  id: string
  alias: string
  role: string
  max_tokens: number
  timeout_ms: number
  picker: boolean
}
interface Catalog {
  schema_version: 1
  gateway_running: boolean
  revision: number
  models: Model[]
  collaborators: Grant[]
}

const emit = defineEmits<{ close: [] }>()
const { http } = useAppStores()
const { t } = useI18n()
const path = '/models/chatgpt'
const catalog = ref<Catalog>()
const rows = ref<Grant[]>([])
const loading = ref(true)
const saving = ref(false)
const saved = ref(false)
const error = ref('')
const selected = ref('')
const findModel = (id: string) => catalog.value?.models.find(m => m.id === id)
const options = computed(() => (catalog.value?.models ?? []).map(m => ({
  value: m.id,
  label: [m.provider_name, m.display_name, m.display_name === m.model ? '' : m.model].filter(Boolean).join(' · '),
})))
const dirty = computed(() => JSON.stringify(rows.value) !== JSON.stringify(catalog.value?.collaborators))
const invalid = computed(() => {
  const names = new Set<string>()
  for (const row of rows.value) {
    if (!findModel(row.id)) return t('settings.sharing.stale')
    if (!/^[a-zA-Z0-9][\w.-]{0,63}$/.test(row.alias) || names.has(row.alias)) return t('settings.sharing.aliasHelp')
    names.add(row.alias)
    if (!row.role.trim() || !Number.isInteger(row.max_tokens) || row.max_tokens < 1 || row.max_tokens > 8192 ||
        !Number.isInteger(row.timeout_ms) || row.timeout_ms < 100 || row.timeout_ms > 120000) return t('settings.sharing.invalid')
  }
  return ''
})

function accept(data: Catalog) {
  if (data?.schema_version !== 1 || !Number.isSafeInteger(data.revision) ||
      !Array.isArray(data.models) || !Array.isArray(data.collaborators)) throw new Error('Invalid catalog')
  catalog.value = data
  rows.value = data.collaborators.map(row => ({ ...row }))
  selected.value = data.models[0]?.id ?? ''
}

async function load() {
  error.value = ''
  loading.value = true
  try { accept(await http.get<Catalog>(path)) }
  catch { error.value = t('settings.sharing.loadFailed') }
  finally { loading.value = false }
}
onMounted(load)

function add() {
  const model = findModel(selected.value)
  if (!model || rows.value.length >= 32) return
  const base = model.model.replace(/[^\w.-]+/g, '-').replace(/^[^a-zA-Z0-9]+/, '').slice(0, 56) || 'model'
  let alias = base
  for (let i = 2; rows.value.some(r => r.alias === alias); i++) alias = base + '-' + i
  rows.value.push({ id: model.id, role: t('settings.sharing.reviewer'), alias, max_tokens: 2048, timeout_ms: 60000, picker: false })
}

async function save() {
  if (!catalog.value || !dirty.value || invalid.value || saving.value) return
  error.value = ''
  saving.value = true
  try {
    const collaborators = rows.value.map(({ id, alias, role, max_tokens, timeout_ms, picker }) =>
      ({ id, alias, role: role.trim(), max_tokens, timeout_ms, picker }))
    accept(await http.put<Catalog>(path, { revision: catalog.value.revision, collaborators }))
    saved.value = true
  } catch (e) {
    error.value = e instanceof HttpResponseError && e.response.status === 409
      ? t('settings.sharing.conflict') : t('settings.sharing.saveFailed')
  } finally { saving.value = false }
}
</script>

<template>
  <AppDialog open :title="t('settings.sharing.title')" :close-label="t('settings.sharing.close')"
    :close-on-overlay="!dirty" @close="!saving && emit('close')">
    <div class="sharing" data-chatgpt-sharing>
      <p class="hint">{{ t('settings.sharing.intro') }}</p>
      <p v-if="loading" role="status">{{ t('run.modelLoading') }}</p>
      <template v-else-if="catalog">
        <div v-if="options.length" class="choose">
          <label for="share-model">{{ t('settings.sharing.model') }}
            <AppSelect id="share-model" v-model="selected" :options="options" :disabled="saving" />
          </label>
          <AppButton variant="secondary" :disabled="saving || rows.length >= 32" data-add-grant @click="add">
            {{ t('settings.sharing.add') }}
          </AppButton>
        </div>
        <p v-else class="hint">{{ t('settings.sharing.empty') }}</p>
        <div v-for="(row, i) in rows" :key="i" class="grant" data-grant>
          <div class="line">
            <div>
              <strong>{{ findModel(row.id)?.model ?? row.alias }}</strong>
              <p v-if="findModel(row.id)" class="hint">{{ findModel(row.id)?.provider_name }} · {{ findModel(row.id)?.protocol }} · {{ findModel(row.id)?.destination }}</p>
              <p v-else class="error">{{ t('settings.sharing.unavailable') }}</p>
            </div>
            <AppButton size="sm" variant="ghost" :disabled="saving" :aria-label="t('settings.sharing.remove', { alias: row.alias })" data-remove-grant @click="rows.splice(i, 1)"><Trash2 :size="16" /></AppButton>
          </div>
          <div class="fields">
            <label>{{ t('settings.sharing.alias') }}<AppInput v-model="row.alias" :disabled="saving" maxlength="64" name="alias" autocomplete="off" /></label>
            <label>{{ t('settings.sharing.role') }}<AppInput v-model="row.role" :disabled="saving" maxlength="128" name="role" autocomplete="off" /></label>
          </div>
          <label v-if="findModel(row.id)?.protocol === 'responses'" class="picker">
            <input v-model="row.picker" type="checkbox" :disabled="saving" data-picker />
            <span>{{ t('settings.sharing.picker') }}</span>
          </label>
          <p v-if="row.picker" class="hint">{{ t('settings.sharing.context') }}</p>
          <details>
            <summary>{{ t('settings.sharing.limits', { tokens: String(row.max_tokens), seconds: String(row.timeout_ms / 1000) }) }}</summary>
            <div class="fields">
              <label>{{ t('settings.sharing.tokens') }}<AppInput :model-value="String(row.max_tokens)" type="number" min="1" max="8192" :disabled="saving" @update:model-value="row.max_tokens = Number($event)" /></label>
              <label>{{ t('settings.sharing.seconds') }}<AppInput :model-value="String(row.timeout_ms / 1000)" type="number" min="0.1" max="120" step="0.1" :disabled="saving" @update:model-value="row.timeout_ms = Number($event) * 1000" /></label>
            </div>
          </details>
        </div>
        <p v-if="!rows.length && options.length" class="hint">{{ dirty ? t('settings.sharing.removing') : t('settings.sharing.none') }}</p>
        <p v-if="rows.some(row => row.picker)" :class="catalog.gateway_running ? 'success' : 'error'" role="status" data-gateway-status>
          {{ t(catalog.gateway_running ? 'settings.sharing.online' : 'settings.sharing.offline') }}
        </p>
        <p v-if="invalid" role="alert" class="error">{{ invalid }}</p>
        <p v-if="saved && !dirty && !rows.some(row => row.picker)" role="status" class="success">{{ t('settings.sharing.saved') }}</p>
      </template>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
    </div>
    <template #footer>
      <AppButton v-if="!catalog && !loading" variant="secondary" @click="load">{{ t('settings.providers.refresh') }}</AppButton>
      <AppButton variant="ghost" :disabled="saving" @click="emit('close')">{{ dirty ? t('settings.providers.cancel') : t('settings.sharing.close') }}</AppButton>
      <AppButton :disabled="!catalog || !dirty || !!invalid" :busy="saving" data-save-grants @click="save">
        {{ catalog && dirty && !rows.length ? t('settings.sharing.revoke') : t('settings.sharing.save') }}
      </AppButton>
    </template>
  </AppDialog>
</template>

<style scoped>
.sharing, .grant { display: grid; gap: var(--space-3); font-size: var(--text-sm); overflow-wrap: anywhere; }
.grant { padding: var(--space-3); border: 1px solid var(--color-border-base); border-radius: var(--radius-md); }
p { margin: 0; line-height: 1.55; }
.picker { display: flex; align-items: center; gap: var(--space-2); cursor: pointer; }
.picker input { margin: 0; accent-color: var(--color-accent); inline-size: 1rem; block-size: 1rem; }
.hint, summary { color: var(--color-text-secondary); }
summary { cursor: pointer; }
details[open] .fields { margin-top: var(--space-2); }
.error { color: var(--color-status-error); }
.success { color: var(--color-status-success); }
.line, .choose { display: flex; gap: var(--space-2); justify-content: space-between; align-items: center; }
.choose { align-items: end; }
label, .line > div { min-inline-size: 0; }
label { display: grid; flex: 1; gap: var(--space-1); }
.fields { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--space-2); }
@media (max-width: 480px) {
  .choose { align-items: stretch; flex-direction: column; }
  .fields { grid-template-columns: 1fr; }
}
</style>
