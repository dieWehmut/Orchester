<script setup lang="ts">
import { ref } from "vue";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{
  disabled: boolean;
  send: (data: string) => boolean;
}>();
const draft = ref("");
const invalid = ref(false);
const controlChars = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/;

function paste(event: ClipboardEvent) {
  // Single-line inputs silently join pasted lines. Reject before that happens.
  if (controlChars.test(event.clipboardData?.getData("text/plain") ?? "")) {
    event.preventDefault();
    invalid.value = true;
  }
}
function submit() {
  if (props.disabled || !draft.value.trim() || invalid.value) return;
  if (controlChars.test(draft.value)) {
    invalid.value = true;
    return;
  }
  // Hand the line and Enter to the same PTY in one frame. Never retry input.
  if (props.send(draft.value + "\r")) draft.value = "";
}
function enter(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229 || event.repeat) return;
  event.preventDefault();
  submit();
}
</script>

<template>
  <div class="terminal-command">
    <p v-if="invalid" class="hint" role="alert">请编辑为单行命令，不含控制字符</p>
    <input
      v-model="draft"
      aria-label="单行命令"
      placeholder="输入命令，发送并回车"
      enterkeyhint="send"
      autocomplete="off"
      autocapitalize="off"
      autocorrect="off"
      spellcheck="false"
      :disabled="disabled"
      @input="invalid = false"
      @keydown.enter="enter"
      @paste="paste"
    />
    <button
      class="primary-button"
      aria-label="发送并回车"
      :disabled="disabled || !draft.trim() || invalid"
      @click="submit"
    >
      <AppIcon name="send" />发送
    </button>
  </div>
</template>

<style scoped>
.terminal-command {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  flex-shrink: 0;
  gap: 8px;
}
.terminal-command p {
  grid-column: 1 / -1;
  margin: 0;
  color: var(--primary);
}
.terminal-command input {
  margin: 0;
  min-height: 48px;
  font-family: var(--font-mono);
  padding: 10px 12px;
}
.terminal-command button {
  padding: 10px 14px;
  gap: 4px;
}
</style>
