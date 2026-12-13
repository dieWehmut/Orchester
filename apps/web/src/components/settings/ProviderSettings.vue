<script setup lang="ts">
import { Users, ChevronRight, Pencil, Plus, Settings2, Trash2 } from '@lucide/vue'
import { AppButton, AppDialog, AppInput, AppSelect } from '@orchester/design'
import { computed, onBeforeUnmount, onMounted, ref, toRaw } from 'vue'
import type { ProviderEditorModelDto } from '@orchester/protokoll'
import type { DiscoveredProviderModel } from '../../api/models'
import { useI18n } from '../../i18n'
import { useAppStores } from '../../stores/app'
import ChatGPTSharing from './ChatGPTSharing.vue'
import ProviderModelEditor from './ProviderModelEditor.vue'

type DiscoveryStatus = 'loading' | 'success' | 'empty' | 'error'
const providerIdPattern = /^[a-z][a-zA-Z0-9._-]*$/
const props = withDefaults(defineProps<{ loadOnMount?: boolean }>(), { loadOnMount: true })
const { t } = useI18n()
const { models } = useAppStores()
const sharing = ref(false)
const editing = ref(false)
const existing = ref(false)
const form = ref<HTMLFormElement | null>(null)
const providerId = ref('')
const name = ref('')
const endpoint = ref('')
const wireApi = ref<'responses' | 'anthropic'>('responses')
const apiKey = ref('')
const catalogModels = ref<ProviderEditorModelDto[]>([])
const editedModel = ref<ProviderEditorModelDto | null>(null)
const editedModelIndex = ref(-1)
const deleteTarget = ref<string | null>(null)
const saving = ref(false)
const saved = ref(false)
const localError = ref('')
const discoveryOpen = ref(false)
const discoveryStatus = ref<DiscoveryStatus>('loading')
const discoveryModels = ref<DiscoveredProviderModel[]>([])
const discoverySelection = ref<Set<string>>(new Set())
const discoveryQuery = ref('')
const pending = computed(() => models.status === 'loading' || models.status === 'refreshing')
const errorMessage = computed(() => models.error?.message ?? '')
const editorDiscovering = computed(() => discoveryOpen.value && discoveryStatus.value === 'loading')
let discoveryController: AbortController | null = null
let editorSession = 0

const options = [
  { value: 'responses', label: 'OpenAI Responses' },
  { value: 'anthropic', label: 'Anthropic Messages' },
] as const
const filteredDiscoveryModels = computed(() => {
  const query = discoveryQuery.value.trim().toLocaleLowerCase()
  return discoveryModels.value.filter(model => !query || `${model.model} ${model.display_name ?? ''}`.toLocaleLowerCase().includes(query))
})
const allFilteredSelected = computed(() => filteredDiscoveryModels.value.length > 0 && filteredDiscoveryModels.value.every(model => discoverySelection.value.has(model.model)))

onMounted(async () => { if (props.loadOnMount) await models.load() })
onBeforeUnmount(() => { editorSession += 1; discoveryController?.abort() })

function closeDiscovery(): void {
  discoveryController?.abort()
  discoveryController = null
  discoveryOpen.value = false
  discoveryStatus.value = 'loading'
  discoveryModels.value = []
  discoverySelection.value = new Set()
  discoveryQuery.value = ''
}

function resetDraft(): void {
  editorSession += 1
  closeDiscovery()
  existing.value = false
  providerId.value = ''
  name.value = ''
  endpoint.value = ''
  wireApi.value = 'responses'
  apiKey.value = ''
  catalogModels.value = []
  editedModel.value = null
  editedModelIndex.value = -1
  localError.value = ''
  saved.value = false
}

function openForm(): void { resetDraft(); editing.value = true }
function cancel(): void { resetDraft(); editing.value = false }
function providerName(id: string): string { return models.catalog?.providers.find(provider => provider.id === id)?.name ?? id }

async function openProvider(id: string): Promise<void> {
  if (saving.value) return
  resetDraft()
  existing.value = true
  providerId.value = id
  saving.value = true
  try {
    const provider = await models.providerDetails(id)
    if (!existing.value || providerId.value !== id) return
    name.value = provider.name
    endpoint.value = provider.base_url
    if (provider.wire_api === 'responses' || provider.wire_api === 'anthropic') wireApi.value = provider.wire_api
    else { localError.value = t('settings.providers.validationFailed'); return }
    catalogModels.value = structuredClone(provider.models).map(model => ({ ...model, input_types: model.input_types ?? ['text'] }))
    editing.value = true
  } catch { localError.value = t('settings.providers.loadFailed') }
  finally { saving.value = false }
}

function modelProfile(model: DiscoveredProviderModel): string {
  const slug = model.model.trim().replace(/[^a-zA-Z0-9._-]+/g, '-').replace(/^-+|-+$/g, '') || 'model'
  let profile = `${providerId.value}.${slug}`
  const profiles = new Set(catalogModels.value.map(entry => entry.profile))
  let suffix = 2
  while (profiles.has(profile)) profile = `${providerId.value}.${slug}-${suffix++}`
  return profile
}

async function discoverEditorModels(): Promise<void> {
  localError.value = ''
  if (!providerIdPattern.test(providerId.value.trim()) || !endpoint.value.trim() || (!existing.value && !apiKey.value.trim())) {
    form.value?.reportValidity()
    if (!providerIdPattern.test(providerId.value.trim())) localError.value = t('settings.providers.idInvalid')
    return
  }
  const session = editorSession
  discoveryController?.abort()
  const controller = new AbortController()
  discoveryController = controller
  discoveryOpen.value = true
  discoveryStatus.value = 'loading'
  discoveryModels.value = []
  discoverySelection.value = new Set(catalogModels.value.map(model => model.model))
  discoveryQuery.value = ''
  try {
    const result = existing.value && !apiKey.value.trim()
      ? await models.discoverProvider(providerId.value, { signal: controller.signal })
      : await models.discoverDraftProvider({
          provider: providerId.value.trim(), name: name.value.trim() || providerId.value.trim(),
          base_url: endpoint.value.trim(), wire_api: wireApi.value,
          ...(apiKey.value.trim() ? { api_key: apiKey.value } : {}),
        }, { signal: controller.signal })
    if (session !== editorSession || discoveryController !== controller) return
    discoveryModels.value = result?.models ?? []
    discoveryStatus.value = discoveryModels.value.length ? 'success' : 'empty'
  } catch (cause) {
    if (session !== editorSession || discoveryController !== controller) return
    if (cause instanceof DOMException && cause.name === 'AbortError') return
    discoveryStatus.value = 'error'
  } finally {
    if (discoveryController === controller) discoveryController = null
  }
}

function toggleDiscovered(model: string): void {
  const selected = new Set(discoverySelection.value)
  if (selected.has(model)) selected.delete(model)
  else selected.add(model)
  discoverySelection.value = selected
}

function toggleAllFiltered(): void {
  const selected = new Set(discoverySelection.value)
  for (const model of filteredDiscoveryModels.value) {
    if (allFilteredSelected.value) selected.delete(model.model)
    else selected.add(model.model)
  }
  discoverySelection.value = selected
}

function updateModelList(): void {
  for (const discovered of discoveryModels.value) {
    if (!discoverySelection.value.has(discovered.model)) continue
    const existingModel = catalogModels.value.find(model => model.model === discovered.model)
    if (existingModel) {
      if (!existingModel.display_name && discovered.display_name) existingModel.display_name = discovered.display_name
      continue
    }
    catalogModels.value.push({ profile: modelProfile(discovered), model: discovered.model, display_name: discovered.display_name ?? null, input_types: ['text'] })
  }
  closeDiscovery()
}

function openModel(index: number): void {
  editedModelIndex.value = index
  editedModel.value = structuredClone(toRaw(catalogModels.value[index]!))
}

function addModel(): void {
  catalogModels.value.push({ profile: `${providerId.value || 'provider'}.${crypto.randomUUID()}`, model: '', display_name: '', input_types: ['text'] })
  openModel(catalogModels.value.length - 1)
}

function closeModel(): void { editedModel.value = null; editedModelIndex.value = -1 }
function removeModel(index: number): void { catalogModels.value.splice(index, 1) }

async function restore(): Promise<void> {
  if (!existing.value || saving.value) return
  saving.value = true
  try { catalogModels.value = structuredClone((await models.providerDetails(providerId.value)).models) }
  catch { localError.value = t('settings.providers.loadFailed') }
  finally { saving.value = false }
}

async function save(): Promise<void> {
  if (saving.value || editorDiscovering.value) return
  localError.value = ''
  if (form.value && !form.value.checkValidity()) { form.value.reportValidity(); return }
  const id = providerId.value.trim()
  if (!providerIdPattern.test(id)) { localError.value = t('settings.providers.idInvalid'); return }
  if (!existing.value && !apiKey.value.trim()) { localError.value = t('settings.providerEditor.newKeyRequired'); return }
  const selectedModels = catalogModels.value.filter(model => model.model.trim())
  if (!id || !endpoint.value.trim() || !selectedModels.length) { localError.value = t('settings.providerEditor.required'); return }
  const profiles = selectedModels.map(model => model.profile)
  if (new Set(profiles).size !== profiles.length) { localError.value = t('settings.providerEditor.duplicate'); return }
  const request = {
    provider: id, name: name.value.trim() || id, base_url: endpoint.value.trim(), wire_api: wireApi.value,
    models: selectedModels.map(model => ({ ...model, model: model.model.trim(), display_name: model.display_name?.trim() || null })),
    ...(apiKey.value.trim() ? { api_key: apiKey.value } : {}),
  }
  apiKey.value = ''
  saving.value = true
  try {
    let result: boolean
    if (existing.value) {
      result = await models.updateProvider(request)
    } else {
      result = await models.saveProvider({
        provider: request.provider, name: request.name, base_url: request.base_url,
        wire_api: request.wire_api, model: selectedModels[0]!.model,
        ...(request.api_key ? { api_key: request.api_key } : {}),
      })
      if (result && selectedModels.length > 1) result = await models.updateProvider(request)
    }
    if (result) { editing.value = false; resetDraft(); saved.value = true }
  } finally { saving.value = false }
}

async function removeProvider(): Promise<void> {
  if (!deleteTarget.value || saving.value) return
  saving.value = true
  try {
    if (await models.deleteProvider(deleteTarget.value)) {
      deleteTarget.value = null
      if (editing.value) cancel()
      saved.value = true
    }
  } finally { saving.value = false }
}
async function refresh(): Promise<void> { await models.load() }
</script>

<template>
  <div class="provider-settings" data-provider-settings>
    <div class="provider-settings__toolbar">
      <AppButton size="sm" variant="secondary" :disabled="saving" @click="openForm"><Plus :size="16" /> {{ t('settings.providers.add') }}</AppButton>
      <AppButton size="sm" variant="secondary" :disabled="saving" data-open-sharing @click="sharing = true"><Users :size="16" /> {{ t('settings.sharing.title') }}</AppButton>
      <AppButton size="sm" variant="ghost" :disabled="pending || saving" @click="refresh">{{ t('settings.providers.refresh') }}</AppButton>
    </div>
    <p v-if="pending && !saving" class="provider-settings__note" role="status">{{ t('run.modelLoading') }}</p>
    <p v-if="localError && !editing" class="provider-settings__error" role="alert">{{ localError }}</p>
    <p v-if="errorMessage" class="provider-settings__error" role="alert">{{ errorMessage }}</p>
    <p v-if="saved" class="provider-settings__success" role="status">{{ t('settings.providers.saved') }}</p>
    <p v-if="models.catalog && !models.catalog.providers.length && !editing" class="provider-settings__note">{{ t('settings.providers.empty') }}</p>
    <ul class="provider-settings__list" data-provider-list :aria-label="t('settings.providers.description')">
      <li v-for="provider in models.catalog?.providers ?? []" :key="provider.id" class="provider-settings__row" :data-provider-id="provider.id">
        <div class="provider-settings__identity"><strong>{{ provider.name }}</strong><span>{{ provider.id }} · {{ provider.model || t('settings.providers.noModels') }}</span></div>
        <span v-if="provider.active" class="provider-settings__active">{{ t('settings.providers.active') }}</span>
        <div class="provider-settings__row-actions">
          <AppButton size="sm" variant="ghost" :aria-label="t('settings.providerEditor.editService')" :disabled="saving" @click="openProvider(provider.id)"><Pencil :size="16" /></AppButton>
          <AppButton size="sm" variant="ghost" :aria-label="t('settings.providerEditor.deleteService')" :disabled="saving" @click="deleteTarget = provider.id"><Trash2 :size="16" /></AppButton>
        </div>
      </li>
    </ul>

    <ChatGPTSharing v-if="sharing" @close="sharing = false" />
    <AppDialog :open="editing" :title="existing ? t('settings.providerEditor.editService') : t('settings.providers.add')" :close-label="t('settings.providers.cancel')" class="provider-settings__dialog" @close="cancel">
      <form ref="form" class="provider-settings__form" data-provider-form @submit.prevent="save">
        <p v-if="localError" class="provider-settings__error" role="alert">{{ localError }}</p>
        <div class="provider-settings__fields">
          <label for="provider-id">{{ t('settings.providers.id') }}
            <AppInput id="provider-id" v-model="providerId" name="provider_id" :placeholder="t('settings.providers.idPlaceholder')" :readonly="existing" required pattern="[a-z][a-zA-Z0-9._-]*" maxlength="120" autocomplete="off" aria-describedby="provider-id-note" />
          </label>
          <p id="provider-id-note" class="provider-settings__note">{{ t('settings.providers.idHint') }}</p>
          <label for="provider-name">{{ t('settings.providers.name') }}
            <AppInput id="provider-name" v-model="name" name="name" :placeholder="providerId.trim() || t('settings.providers.namePlaceholder')" maxlength="256" autocomplete="off" />
          </label>
          <label for="provider-endpoint">{{ t('settings.providers.endpoint') }}
            <AppInput id="provider-endpoint" v-model="endpoint" name="base_url" type="url" :placeholder="t('settings.providers.endpointPlaceholder')" required maxlength="256" autocomplete="url" />
          </label>
          <label for="provider-protocol">{{ t('settings.providers.protocol') }}
            <AppSelect id="provider-protocol" v-model="wireApi" name="wire_api" :options="options" />
          </label>
          <label class="provider-settings__key" for="provider-key">{{ t('settings.providerEditor.apiKey') }}
            <AppInput id="provider-key" v-model="apiKey" type="password" name="api_key" :required="!existing" :placeholder="existing ? t('settings.providerEditor.savedKey') : 'sk-…'" maxlength="4096" autocomplete="new-password" aria-describedby="provider-key-note" />
          </label>
          <p v-if="existing" id="provider-key-note" class="provider-settings__note">{{ t('settings.providerEditor.savedKey') }}</p>
        </div>
        <div class="provider-settings__catalog-heading">
          <h3>{{ t('settings.providerEditor.catalog') }}</h3>
          <AppButton size="sm" variant="ghost" :disabled="saving || editorDiscovering" :busy="editorDiscovering" @click="discoverEditorModels">{{ editorDiscovering ? t('settings.providerEditor.discovering') : t('settings.providerEditor.discover') }}</AppButton>
        </div>
        <ul v-if="catalogModels.length" class="provider-settings__models">
          <li v-for="(entry, index) in catalogModels" :key="entry.profile">
            <button type="button" class="provider-settings__model-edit" :disabled="saving || editorDiscovering" :aria-label="`${t('settings.providerEditor.editModel')}: ${entry.display_name || entry.model || t('settings.providerEditor.modelNumber', { index: String(index + 1) })}`" @click="openModel(index)"><Settings2 :size="16" /><span>{{ entry.display_name || entry.model || t('settings.providerEditor.modelNumber', { index: String(index + 1) }) }}</span><ChevronRight :size="16" /></button>
            <AppButton size="sm" variant="ghost" :disabled="saving || editorDiscovering" :aria-label="t('settings.providerEditor.removeModel', { index: String(index + 1) })" @click="removeModel(index)"><Trash2 :size="16" /></AppButton>
          </li>
        </ul>
        <p v-else class="provider-settings__empty-models">{{ t('settings.providerEditor.emptyModels') }}</p>
        <div class="provider-settings__catalog-actions">
          <AppButton size="sm" variant="ghost" :disabled="saving || editorDiscovering" @click="addModel"><Plus :size="15" /> {{ t('settings.providerEditor.addModel') }}</AppButton>
          <AppButton v-if="existing" size="sm" variant="ghost" :disabled="saving || editorDiscovering" @click="restore">{{ t('settings.providerEditor.restore') }}</AppButton>
        </div>
        <div class="provider-settings__form-actions">
          <AppButton type="button" variant="secondary" :disabled="saving" @click="cancel">{{ t('settings.providers.cancel') }}</AppButton>
          <AppButton type="submit" :busy="saving" :disabled="editorDiscovering">{{ t('settings.providerEditor.save') }}</AppButton>
        </div>
      </form>
    </AppDialog>

    <AppDialog :open="discoveryOpen" :title="t('settings.providerEditor.chooseModels')" :description="t('settings.providerEditor.chooseModelsHint')" :close-label="t('settings.providers.cancel')" class="provider-settings__discovery-dialog" @close="closeDiscovery">
      <div v-if="discoveryStatus === 'loading'" class="provider-settings__discovery-status" role="status">{{ t('settings.providerEditor.discovering') }}</div>
      <div v-else-if="discoveryStatus === 'error'" class="provider-settings__error" role="alert">{{ t('settings.providerEditor.discoverFailed') }}</div>
      <template v-else>
        <div class="provider-settings__discovery-tools">
          <AppInput v-model="discoveryQuery" type="search" :aria-label="t('settings.providerEditor.searchModels')" :placeholder="t('settings.providerEditor.searchModels')" />
          <AppButton size="sm" variant="ghost" :disabled="!filteredDiscoveryModels.length" @click="toggleAllFiltered">{{ allFilteredSelected ? t('settings.providerEditor.clearAll') : t('settings.providerEditor.selectAll') }}</AppButton>
        </div>
        <p v-if="!filteredDiscoveryModels.length" class="provider-settings__note">{{ discoveryStatus === 'empty' ? t('settings.providerEditor.discoverEmpty') : t('settings.providerEditor.noMatchingModels') }}</p>
        <ul v-else class="provider-settings__discovered-models" data-discovery-models>
          <li v-for="entry in filteredDiscoveryModels" :key="entry.model"><label><input type="checkbox" :checked="discoverySelection.has(entry.model)" @change="toggleDiscovered(entry.model)" /><span>{{ entry.display_name || entry.model }}</span><small v-if="entry.display_name && entry.display_name !== entry.model">{{ entry.model }}</small></label></li>
        </ul>
      </template>
      <template #footer>
        <AppButton variant="secondary" @click="closeDiscovery">{{ t('settings.providers.cancel') }}</AppButton>
        <AppButton :disabled="discoveryStatus === 'loading'" @click="updateModelList">{{ t('settings.providerEditor.updateList') }}</AppButton>
      </template>
    </AppDialog>

    <ProviderModelEditor v-if="editedModel" :model="editedModel" :index="editedModelIndex" @update:model-value="catalogModels[editedModelIndex] = $event" @remove="removeModel(editedModelIndex); closeModel()" @close="closeModel" @cancel="closeModel" />
    <AppDialog :open="!!deleteTarget" :title="t('settings.providerEditor.deleteService')" :close-label="t('settings.providers.cancel')" @close="deleteTarget = null">
      <p>{{ t('settings.providerEditor.deleteWarning') }}</p>
      <p v-if="deleteTarget"><strong>{{ providerName(deleteTarget) }}</strong></p>
      <template #footer>
        <AppButton variant="secondary" :disabled="saving" @click="deleteTarget = null">{{ t('settings.providers.cancel') }}</AppButton>
        <AppButton variant="danger" :busy="saving" @click="removeProvider">{{ t('settings.providerEditor.confirmDelete') }}</AppButton>
      </template>
    </AppDialog>
  </div>
</template>

<style scoped>
.provider-settings { display: grid; gap: var(--space-4); }
.provider-settings__toolbar, .provider-settings__row, .provider-settings__row-actions, .provider-settings__catalog-heading, .provider-settings__catalog-actions, .provider-settings__form-actions, .provider-settings__discovery-tools { display: flex; align-items: center; gap: var(--space-2); }
.provider-settings__toolbar { flex-wrap: wrap; }
.provider-settings__catalog-heading { justify-content: space-between; }
.provider-settings__list { display: grid; gap: var(--space-2); margin: 0; padding: 0; list-style: none; }
.provider-settings__row { flex-wrap: wrap; padding: var(--space-3); border: 1px solid var(--color-border-base); border-radius: var(--radius-md); }
.provider-settings__identity { display: grid; flex: 1; min-inline-size: 0; gap: var(--space-1); overflow-wrap: anywhere; }
.provider-settings__identity span, .provider-settings__note { color: var(--color-text-secondary); font-size: var(--text-sm); }
.provider-settings__active, .provider-settings__success { color: var(--color-status-success); font-size: var(--text-sm); }
.provider-settings__error { color: var(--color-status-error); }
.provider-settings__form { display: grid; gap: var(--space-4); }
.provider-settings__fields { display: grid; gap: var(--space-3); }
.provider-settings__fields label { display: grid; gap: var(--space-2); font-size: var(--text-sm); }
.provider-settings__fields p { margin: calc(-1 * var(--space-2)) 0 0; }
.provider-settings__catalog-heading h3 { margin: 0; font-size: var(--text-base); }
.provider-settings__models { display: grid; gap: var(--space-2); margin: 0; padding: 0; list-style: none; }
.provider-settings__models li { display: flex; align-items: center; gap: var(--space-2); padding: var(--space-1) var(--space-2); border: 1px solid var(--color-border-base); border-radius: var(--radius-md); }
.provider-settings__model-edit { display: flex; flex: 1; min-inline-size: 0; min-block-size: 2.25rem; align-items: center; gap: var(--space-2); border: 0; background: transparent; color: var(--color-text-primary); text-align: start; cursor: pointer; }
.provider-settings__model-edit span { flex: 1; overflow-wrap: anywhere; }
.provider-settings__catalog-actions { flex-wrap: wrap; justify-content: space-between; }
.provider-settings__form-actions { justify-content: flex-end; padding-block-start: var(--space-3); border-block-start: 1px solid var(--color-border-base); }
.provider-settings__empty-models { padding: var(--space-4); border: 1px dashed var(--color-border-control); border-radius: var(--radius-md); color: var(--color-text-secondary); text-align: center; }
.provider-settings__discovery-tools :first-child { flex: 1; min-inline-size: 0; }
.provider-settings__discovered-models { display: grid; max-block-size: min(50vh, 25rem); gap: var(--space-1); margin: 0; padding: 0; overflow-y: auto; list-style: none; }
.provider-settings__discovered-models label { display: flex; align-items: center; gap: var(--space-3); min-block-size: 2.75rem; padding: var(--space-2); border-radius: var(--radius-sm); cursor: pointer; }
.provider-settings__discovered-models label:hover { background: var(--color-bg-element); }
.provider-settings__discovered-models input { inline-size: 1.1rem; block-size: 1.1rem; flex: 0 0 auto; accent-color: var(--color-accent); }
.provider-settings__discovered-models small { color: var(--color-text-secondary); overflow-wrap: anywhere; }
.provider-settings__discovery-status { padding: var(--space-5); text-align: center; }
button:focus-visible { outline: 2px solid var(--color-border-focus); outline-offset: 2px; }
button:disabled { cursor: not-allowed; opacity: .5; }
@media (max-width: 599px) {
  .provider-settings__toolbar { align-items: stretch; flex-direction: column; }
  .provider-settings__row-actions { margin-inline-start: auto; }
  .provider-settings__catalog-heading { align-items: flex-start; }
  .provider-settings__discovery-tools { align-items: stretch; }
}
</style>
