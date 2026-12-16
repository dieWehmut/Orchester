import { onBeforeUnmount, onMounted, ref } from "vue";
import { isHistoryReturning, returnThroughHistory } from "../history";

export type Tab = "dashboard" | "tasks" | "projects" | "settings";
export type ChildPage = "devices" | "appearance" | "about" | "folders" | "agents" | "output" | "terminal";
export type Screen = Tab | ChildPage;
type PageEntry = { owner: string; tab: Tab; screen: Screen };
let previousCleanup: Promise<void> = Promise.resolve();

// Older Android system WebViews (for example the stock Android 11 build,
// Chromium 83) predate crypto.randomUUID, so fall back to getRandomValues.
function randomOwner(): string {
  const cryptoApi = globalThis.crypto
  if (typeof cryptoApi?.randomUUID === 'function') return cryptoApi.randomUUID()
  const bytes = cryptoApi.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6]! & 0x0f) | 0x40
  bytes[8] = (bytes[8]! & 0x3f) | 0x80
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}

// A WebView reload can restore a picker marker from the previous page that no
// component owns anymore. Never carry it into the freshly mounted app's state.
function withoutPicker(state: unknown): unknown {
  if (!state || typeof state !== "object" || !("orchesterPicker" in state))
    return state;
  const rest = { ...(state as Record<string, unknown>) };
  delete rest.orchesterPicker;
  return rest;
}

export function usePageNavigation() {
  const tab = ref<Tab>("dashboard");
  const screen = ref<Screen>("dashboard");
  const owner = randomOwner();
  let originalState: unknown;
  let pending: PageEntry | undefined;
  let synchronizing: Promise<void> | undefined;
  let disposed = false;
  let ready = false;

  function entry(): PageEntry | undefined {
    const value = window.history.state?.orchesterPage;
    return value?.owner === owner ? value : undefined;
  }
  function rootState(parent: Tab) {
    return { ...(originalState as object), orchesterPage: { owner, tab: parent, screen: parent } };
  }
  function write(target: PageEntry) {
    window.history.replaceState(rootState(target.tab), "");
    if (target.screen !== target.tab)
      window.history.pushState({ ...rootState(target.tab), orchesterPage: target }, "");
  }

  function synchronize(): Promise<void> {
    if (synchronizing) return synchronizing;
    if (!ready) return Promise.resolve();
    synchronizing = Promise.resolve().then(async () => {
      try {
        while (pending || disposed) {
          const current = entry();
          if (current && (current.screen !== current.tab || window.history.state?.orchesterPicker)) {
            await returnThroughHistory();
            continue;
          }
          if (disposed) {
            if (current) window.history.replaceState(originalState, "");
            break;
          }
          // Use the latest target after traversal; rapid tab changes supersede
          // earlier ones, and an old popstate cannot restore a departed page.
          const target = pending!;
          pending = undefined;
          write(target);
        }
      } finally {
        // Release ownership before the loop's promise resolves. A child opened
        // in the following microtask must be able to start a new synchronization.
        synchronizing = undefined;
      }
    });
    return synchronizing;
  }

  function navigate(next: Tab) {
    if (disposed) return;
    tab.value = next;
    screen.value = next;
    pending = { owner, tab: next, screen: next };
    void synchronize();
  }
  function openPage(next: ChildPage) {
    if (disposed) return;
    const target = { owner, tab: tab.value, screen: next };
    screen.value = next;
    if (!ready || synchronizing || isHistoryReturning() || window.history.state?.orchesterPicker) {
      pending = target;
      void synchronize();
    } else if (entry()?.screen !== entry()?.tab) {
      // Folder -> Agent remains one child of the original project tab.
      window.history.replaceState({ ...rootState(tab.value), orchesterPage: target }, "");
    } else {
      write(target);
    }
  }
  function back() {
    if (window.history.state?.orchesterPicker) {
      void returnThroughHistory();
      return;
    }
    if (screen.value !== tab.value) navigate(tab.value);
  }
  function onHistoryBack() {
    if (pending || synchronizing || disposed) return;
    const current = entry();
    if (!current) return;
    tab.value = current.tab;
    screen.value = current.screen;
  }
  function nativeBack(): boolean {
    // Android and header/picker navigation must share the same pending traversal.
    if (!ready || synchronizing || pending || isHistoryReturning()) return true;
    if (window.history.state?.orchesterPicker || screen.value !== tab.value) {
      void returnThroughHistory();
      return true;
    }
    return false;
  }
  onMounted(async () => {
    window.orchesterHandleBack = nativeBack;
    await previousCleanup;
    if (disposed) return;
    originalState = withoutPicker(window.history.state);
    ready = true;
    window.history.replaceState(rootState(tab.value), "");
    window.addEventListener("popstate", onHistoryBack);
    void synchronize();
  });
  onBeforeUnmount(() => {
    disposed = true;
    pending = undefined;
    if (window.orchesterHandleBack === nativeBack) delete window.orchesterHandleBack;
    window.removeEventListener("popstate", onHistoryBack);
    if (ready) previousCleanup = synchronize();
  });
  return { tab, screen, navigate, openPage, back };
}
