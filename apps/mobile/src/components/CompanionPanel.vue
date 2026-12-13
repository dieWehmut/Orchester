<script lang="ts">
import { registerPlugin, Capacitor } from "@capacitor/core";

type Host = { name: string; address: string; network: string };
export type PairingScan = { address: string; code: string; expiresAt: number };
// Keep one shared registration so every panel talks to the same plugin proxy.
export const companion = registerPlugin<{
  find(options: { hint: string }): Promise<{ devices: Host[] }>;
  checkUpdate(): Promise<void>;
  scanPairing(): Promise<PairingScan>;
}>("Companion");
</script>

<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{
  discovery?: boolean;
  hint?: string;
  disabled?: boolean;
  scan?: boolean;
}>();
const emit = defineEmits<{ select: [address: string]; scanned: [scan: PairingScan] }>();

const android = Capacitor.isNativePlatform() && Capacitor.getPlatform() === "android";
const devices = ref<Host[]>([]);
const finding = ref(false);
const findError = ref(false);
const checking = ref(false);
const updateError = ref(false);
const scanning = ref(false);
const scanError = ref(false);
let mounted = true;
onUnmounted(() => {
  mounted = false;
});

async function scanPairing() {
  if (scanning.value) return;
  scanning.value = true;
  scanError.value = false;
  try {
    const result = await companion.scanPairing();
    // A page left while the camera was open must not overwrite the next draft.
    if (mounted) emit("scanned", result);
  } catch {
    // The plugin keeps failures generic; never surface payload details.
    if (mounted) scanError.value = true;
  } finally {
    if (mounted) scanning.value = false;
  }
}

async function find(hint: string) {
  if (finding.value) return;
  finding.value = true;
  findError.value = false;
  devices.value = [];
  try {
    devices.value = (await companion.find({ hint })).devices ?? [];
  } catch {
    findError.value = true;
  } finally {
    finding.value = false;
  }
}

async function checkUpdate() {
  if (checking.value) return;
  checking.value = true;
  updateError.value = false;
  try {
    await companion.checkUpdate();
  } catch {
    updateError.value = true;
  } finally {
    checking.value = false;
  }
}

onMounted(() => {
  // Only a manual refresh may send the address from the form.
  if (android && props.discovery) void find("");
});
</script>

<template>
  <div v-if="android" class="companion" :class="{ discovery }">
    <div class="actions">
      <button
        v-if="discovery"
        type="button"
        class="text-button"
        :disabled="finding"
        @click="find(hint?.trim() || '')"
      >{{ finding ? "正在查找…" : "刷新设备" }}</button>
      <strong v-else>GitHub Releases</strong>
      <button type="button" class="text-button" :disabled="checking" @click="checkUpdate">
        {{ checking ? "正在检查…" : "检查更新" }}
      </button>
    </div>
    <p v-if="updateError" class="hint" role="status">无法检查更新，请稍后重试。</p>
    <template v-if="discovery">
      <template v-if="scan">
        <button
          type="button"
          class="tonal-button scan-button"
          :disabled="disabled || scanning"
          @click="scanPairing"
        >
          <AppIcon name="scan" />{{ scanning ? "正在打开相机…" : "扫码配对" }}
        </button>
        <p v-if="scanError" class="hint scan-error" role="status">
          扫码未完成或二维码无效，请重试，也可手动输入。
        </p>
      </template>
      <p class="hint" role="status">
        <template v-if="findError">查找失败，仍可手动连接。</template>
        <template v-else-if="!finding && !devices.length">未发现电脑，可手动连接。</template>
        <template v-else-if="devices.length">点选电脑填入地址，或</template>输入局域网地址、Tailscale IP 或 MagicDNS 短名后刷新。
      </p>
      <div v-if="devices.length" class="devices">
        <button
          v-for="host in devices"
          :key="host.address"
          type="button"
          :disabled="disabled"
          :aria-pressed="hint === host.address"
          @click="$emit('select', host.address)"
        >
          <span><strong>{{ host.name }}</strong><small>{{ host.address }}</small></span>
          <small>{{ host.network }}</small>
        </button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.companion {
  padding: 6px 12px 6px 18px;
  font-size: 15px;
  border-top: 1px solid var(--line);
}
.discovery {
  padding: 0;
  margin-bottom: 20px;
  border: 0;
}
.form-panel label + .discovery {
  margin-top: -16px;
}
.actions, .devices button {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.devices {
  max-height: 12rem;
  overflow-y: auto;
  margin-top: 8px;
  border-radius: 14px;
  background: var(--raised);
}
.devices button {
  width: 100%;
  padding: 10px 14px;
  text-align: left;
  overflow-wrap: anywhere;
}
.devices button + button {
  border-top: 1px solid var(--line);
}
.devices small {
  display: block;
  margin-top: 3px;
  color: var(--muted);
}
.devices button[aria-pressed="true"] strong {
  color: var(--primary);
}
.scan-button {
  width: 100%;
  margin-bottom: 12px;
}
.scan-button svg {
  width: 20px;
  height: 20px;
}
.scan-error {
  margin-bottom: 12px;
}
</style>
