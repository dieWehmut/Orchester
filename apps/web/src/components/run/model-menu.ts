import type { ModelCatalogDto, ModelChoiceDto } from '@orchester/protokoll'

export interface ModelMenuChoice {
  id: string
  label: string
  description?: string | undefined
  checked: boolean
  disabled?: boolean
}

export interface ModelMenuGroup {
  id: string
  label: string
  choices: ModelMenuChoice[]
}

export const REASONING_EFFORTS = ['minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'ultra'] as const

export function effortName(value: string): string {
  return REASONING_EFFORTS.some(name => name === value)
    ? value.charAt(0).toUpperCase() + value.slice(1)
    : value
}

type ReasoningChoice = Pick<
  ModelChoiceDto,
  'reasoning_effort' | 'plan_reasoning_effort' | 'reasoning_levels'
>

interface MenuCandidate {
  kind: 'provider' | 'profile' | 'active'
  choice: ModelMenuChoice
  provider: string
  model: string | null
  reasoning: string
}

interface CandidateGroup {
  id: string
  label: string
  candidates: MenuCandidate[]
}

/**
 * The reasoning settings that make two rows different choices even when they
 * name the same model. A provider switch keeps the active settings, so the
 * provider row uses the active choice as its fingerprint.
 */
function reasoningKey(choice: ReasoningChoice | null | undefined): string {
  return JSON.stringify([
    choice?.reasoning_effort ?? null,
    choice?.plan_reasoning_effort ?? null,
    choice?.reasoning_levels?.map(level => [level.level, level.api_value]) ?? null,
  ])
}

/**
 * A provider row and a profile row are the same choice when both resolve to
 * the same model through the same provider with the same reasoning settings.
 * Keep exactly one of them, preferring whichever is currently selected so the
 * check mark and its selection route survive. Profiles with another reasoning
 * configuration, and providers with another identity, stay separate.
 */
function collapseProviderProfileDuplicates(group: CandidateGroup): void {
  const provider = group.candidates.find(
    candidate => candidate.kind === 'provider' && candidate.model !== null,
  )
  if (!provider) return
  const duplicates = group.candidates.filter(
    candidate =>
      candidate.kind !== 'provider' &&
      candidate.provider === provider.provider &&
      candidate.model === provider.model &&
      candidate.reasoning === provider.reasoning,
  )
  if (!duplicates.length) return
  const selected = duplicates.find(candidate => candidate.choice.checked)
  group.candidates = group.candidates.filter(candidate => {
    if (candidate === provider) return selected === undefined
    return !duplicates.includes(candidate) || candidate === selected
  })
}

/** Group by provider identity, never by its display name or a profile name. */
export function modelMenuGroups(catalog: ModelCatalogDto | null): ModelMenuGroup[] {
  if (!catalog) return []
  const active = catalog.active.state === 'configured' ? catalog.active.choice : null
  const providerReasoning = reasoningKey(active)
  const groups = new Map<string, CandidateGroup>()
  const group = (id: string, label: string) => {
    if (!groups.has(id)) groups.set(id, { id, label, candidates: [] })
    return groups.get(id)!
  }
  for (const provider of catalog.providers) {
    group(provider.id, provider.name).candidates.push({
      kind: 'provider',
      provider: provider.id,
      model: provider.model,
      reasoning: providerReasoning,
      choice: {
        id: `provider:${provider.id}`,
        label: provider.model || provider.name,
        description: provider.state === 'unavailable' ? provider.reason || provider.field || '' : undefined,
        disabled: provider.state !== 'selectable',
        checked: catalog.selected_provider
          ? catalog.selected_provider === provider.id
          : !active?.profile && active?.provider === provider.id,
      },
    })
  }
  for (const profile of catalog.profiles) {
    group(profile.provider, profile.provider_name).candidates.push({
      kind: 'profile',
      provider: profile.provider,
      model: profile.model,
      reasoning: reasoningKey(profile),
      choice: {
        id: `profile:${profile.profile}`,
        label: profile.display_name || profile.model,
        description: [profile.display_name ? profile.model : profile.profile !== profile.model ? profile.profile : '', profile.context_window ? `${profile.context_window.toLocaleString()} context` : '', profile.max_output_tokens ? `${profile.max_output_tokens.toLocaleString()} output` : ''].filter(Boolean).join(' · ') || undefined,
        checked: !catalog.selected_provider && active?.profile === profile.profile,
      },
    })
  }
  if (active && !Array.from(groups.values()).some(item => item.candidates.some(candidate => candidate.choice.checked))) {
    group(active.provider, active.provider_name).candidates.unshift({
      kind: 'active',
      provider: active.provider,
      model: active.model,
      reasoning: providerReasoning,
      choice: {
        id: active.profile ? `profile:${active.profile}` : 'configured:',
        label: active.display_name || active.model,
        description: active.profile || undefined,
        checked: true,
      },
    })
  }
  return Array.from(groups.values(), item => {
    collapseProviderProfileDuplicates(item)
    return {
      id: item.id,
      label: item.label,
      choices: item.candidates.map(candidate => candidate.choice),
    }
  })
}

/** Undefined/null inherits legacy defaults; an explicit empty catalog disables reasoning. */
export function modelReasoningNames(catalog: ModelCatalogDto | null): string[] {
  const active = catalog?.active.state === 'configured' ? catalog.active.choice : null
  const configured = active?.reasoning_levels ?? catalog?.profiles.find(profile => profile.profile === active?.profile)?.reasoning_levels
  if (configured !== undefined && configured !== null) return configured.map(entry => entry.level)
  const names: string[] = [...REASONING_EFFORTS]
  if (active?.reasoning_effort && !names.includes(active.reasoning_effort)) names.push(active.reasoning_effort)
  return names
}
