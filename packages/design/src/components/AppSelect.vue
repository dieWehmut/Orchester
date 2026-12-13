<script setup lang="ts">
import { computed } from 'vue'

import type { AppSelectOption } from './form-types'

const props = withDefaults(
  defineProps<{
    modelValue: string
    options: readonly AppSelectOption[]
    id?: string
    name?: string
    placeholder?: string
    describedBy?: string
    invalid?: boolean
    required?: boolean
    disabled?: boolean
  }>(),
  { invalid: false, required: false, disabled: false },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

const optionalAttributes = computed<Record<string, string>>(() => {
  const attributes: Record<string, string> = {}
  if (props.id) attributes.id = props.id
  if (props.name) attributes.name = props.name
  if (props.describedBy) attributes['aria-describedby'] = props.describedBy
  if (props.invalid) attributes['aria-invalid'] = 'true'
  if (props.required) attributes['aria-required'] = 'true'
  return attributes
})

function onChange(event: Event): void {
  const target = event.target
  if (target instanceof HTMLSelectElement) emit('update:modelValue', target.value)
}
</script>

<template>
  <select
    v-bind="optionalAttributes"
    class="app-select"
    :value="modelValue"
    :required="required"
    :disabled="disabled"
    @change="onChange"
  >
    <option v-if="placeholder" value="" disabled>{{ placeholder }}</option>
    <option
      v-for="option in options"
      :key="option.value"
      :value="option.value"
      :disabled="option.disabled === true"
    >
      {{ option.label }}
    </option>
  </select>
</template>

<style scoped>
.app-select {
  display: block;
  width: 100%;
  min-width: 0;
  min-height: var(--control-height-md);
  padding: 0 var(--space-8) 0 var(--space-3);
  border: 1px solid var(--color-border-control);
  border-radius: var(--radius-sm);
  /* The chevron is two painted triangles, so it hangs off the middle of the
     field rather than a pixel count from its top: a taller control keeps the
     arrow centred without a second rule. */
  background:
    var(--color-bg-input)
    linear-gradient(45deg, transparent 50%, var(--color-text-tertiary) 50%) calc(100% - 16px)
      center / 6px 6px no-repeat,
    linear-gradient(135deg, var(--color-text-tertiary) 50%, transparent 50%) calc(100% - 12px)
      center / 6px 6px no-repeat;
  color: var(--color-text-primary);
  font: inherit;
  line-height: var(--leading-normal);
  cursor: pointer;
  appearance: none;
  transition:
    border-color var(--transition-fast) var(--ease-out),
    box-shadow var(--transition-fast) var(--ease-out);
}

.app-select:hover:not(:disabled) {
  border-color: var(--color-border-control-hover);
}

/* Focus answers with the shared ring plus a soft accent halo, the same family
   the inputs beside it belong to. */
.app-select:focus-visible {
  border-color: var(--color-accent);
  outline: 2px solid var(--color-border-focus);
  outline-offset: 2px;
  box-shadow: 0 0 0 3px var(--color-accent-muted);
}

.app-select[aria-invalid='true'] {
  border-color: var(--color-status-error);
}

.app-select[aria-invalid='true']:focus-visible {
  border-color: var(--color-status-error);
}

.app-select:disabled {
  cursor: not-allowed;
  opacity: 0.55;
}

/* The popup is drawn by the platform from these two roles. Naming the option
   colours keeps the open list legible in both themes even where the field's
   own paint does not reach inside it. */
.app-select option {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.app-select option:checked {
  color: var(--color-accent);
}

.app-select option:disabled {
  color: var(--color-text-disabled);
}
</style>
