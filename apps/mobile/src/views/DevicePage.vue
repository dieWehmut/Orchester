<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from "vue";
import AppIcon from "../components/AppIcon.vue";
import CompanionPanel, { type PairingScan } from "../components/CompanionPanel.vue";
type Device = { name: string; address: string };
defineProps<{
  devices: Device[];
  connected: string;
  busy: boolean;
  connectionStatus: string;
  native: boolean;
}>();
const address = defineModel<string>("address", { required: true });
const code = defineModel<string>("code", { required: true });
const name = defineModel<string>("name", { required: true });
defineEmits<{ connect: [device?: Device]; forget: [device: Device] }>();

const codeVisible = ref(false);
const scanned = ref<{ address: string; expiresAt: number } | null>(null);

// The scan is a draft until the user presses connect. Set the target first so
// the address input handler cannot wipe the freshly scanned code.
function applyScan(scan: PairingScan) {
  codeVisible.value = false;
  address.value = scan.address;
  code.value = scan.code;
  scanned.value = { address: scan.address, expiresAt: scan.expiresAt };
}

// Manual edits arrive as input events. Programmatic target changes (scan,
// saved-host selection) never fire them and are handled where they happen.
function onAddressInput() {
  code.value = "";
  scanned.value = null;
}
watch(code, () => {
  if (!code.value) codeVisible.value = false;
});

// Leaving the app (window blur or backgrounding) hides the code again.
// Moving focus inside the page, for example onto the eye button, keeps it.
function hideCode() {
  codeVisible.value = false;
}
function onVisibility() {
  if (document.hidden) hideCode();
}
onMounted(() => {
  window.addEventListener("blur", hideCode);
  document.addEventListener("visibilitychange", onVisibility);
});
onUnmounted(() => {
  codeVisible.value = false;
  window.removeEventListener("blur", hideCode);
  document.removeEventListener("visibilitychange", onVisibility);
});

function scannedExpiry() {
  const expiresAt = scanned.value?.expiresAt;
  if (!expiresAt || !Number.isFinite(expiresAt)) return "";
  return new Date(expiresAt).toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function selectHost(next: string) {
  code.value = "";
  scanned.value = null;
  address.value = next;
}
</script>
<template>
  <h2 v-if="devices.length" class="subheading">已保存的电脑</h2>
  <div v-if="devices.length" class="list-panel device-list">
    <div v-for="device in devices" :key="device.address" class="saved-device">
      <button
        class="list-row"
        :disabled="busy"
        :aria-pressed="connected === device.address"
        @click="$emit('connect', device)"
      >
        <span class="icon-disc secondary"><AppIcon name="computer" /></span
        ><span class="row-copy"
          ><strong>{{ device.name }}</strong
          ><small>{{ device.address }}</small></span
        ><AppIcon class="chevron" name="chevron" /></button
      ><button
        class="text-button remove-device"
        :disabled="busy"
        @click="$emit('forget', device)"
      >
        从本机移除
      </button>
    </div>
  </div>
  <h2 class="subheading">连接电脑</h2>
  <form class="panel form-panel" @submit.prevent="$emit('connect')">
    <label
      >电脑 IP 或地址<input
        v-model="address"
        @input="onAddressInput"
        placeholder="192.168.1.20:7337"
        required
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        inputmode="url" />
    </label>
    <CompanionPanel
      discovery
      scan
      :hint="address"
      :disabled="busy"
      @select="selectHost"
      @scanned="applyScan"
    />
    <label
      >手机名称<input
        v-model="name"
        maxlength="64"
        required
        autocomplete="nickname" /></label
    >
    <div class="code-field">
      <label for="pairing-code">电脑配对码</label>
      <div class="code-input">
        <input
          id="pairing-code"
          v-model="code"
          placeholder="电脑显示的配对码"
          :type="codeVisible ? 'text' : 'password'"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
        />
        <button
          type="button"
          class="code-toggle"
          :aria-label="codeVisible ? '隐藏配对码' : '显示配对码'"
          :aria-pressed="codeVisible"
          aria-controls="pairing-code"
          @click="codeVisible = !codeVisible"
        >
          <AppIcon :name="codeVisible ? 'eye-off' : 'eye'" />
        </button>
      </div>
    </div>
    <p v-if="scanned" class="hint scan-confirm" role="status">
      已读取二维码，请确认电脑地址 <strong>{{ scanned.address }}</strong
      ><template v-if="scannedExpiry()">，配对码 {{ scannedExpiry() }} 前有效</template
      >。点击「配对并连接」才会提交；若已在电脑上撤销或过期，请重新扫码。
    </p>
    <button class="primary-button full-width" :disabled="busy">
      {{ connectionStatus === "connecting" ? "正在连接…" : "配对并连接" }}
    </button>
  </form>
  <p class="hint page-note">
    {{
      native
        ? "配对凭据安全保存在手机上，点击已保存的电脑即可重连。"
        : "浏览器仅在本次会话保存凭据；安装版可保存配对。"
    }}请在可信局域网或 VPN 内连接。
  </p>
</template>

<style scoped>
.code-field {
  margin-bottom: 24px;
}
.code-field label {
  margin-bottom: 0;
}
.code-input {
  position: relative;
}
.code-input input {
  padding-right: 60px;
}
.code-toggle {
  position: absolute;
  top: 10px;
  right: 2px;
  bottom: 0;
  min-height: 48px;
  width: 52px;
  display: grid;
  place-items: center;
  border-radius: 14px;
  color: var(--muted);
}
.code-toggle[aria-pressed="true"] {
  color: var(--primary);
}
.scan-confirm {
  overflow-wrap: anywhere;
  background: var(--raised);
  border-radius: 14px;
  padding: 12px 14px;
  margin-bottom: 16px;
}
.scan-confirm strong {
  color: var(--text);
}
</style>
