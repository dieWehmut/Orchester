// @vitest-environment jsdom
import { createApp, nextTick, type App } from "vue";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  isNativePlatform: vi.fn(),
  getPlatform: vi.fn(),
  find: vi.fn(),
  checkUpdate: vi.fn(),
  scanPairing: vi.fn(),
  get: vi.fn(),
  request: vi.fn(),
}));
vi.mock("@capacitor/core", () => ({
  Capacitor: native,
  CapacitorHttp: { request: native.request },
  registerPlugin: (name: string) => {
    if (name === "Companion")
      return { find: native.find, checkUpdate: native.checkUpdate, scanPairing: native.scanPairing };
    if (name === "Credentials") return { get: native.get };
    throw new Error(`Unexpected plugin ${name}`);
  },
}));

let app: App;
let root: HTMLElement;

beforeEach(async () => {
  vi.resetAllMocks();
  native.isNativePlatform.mockReturnValue(true);
  native.getPlatform.mockReturnValue("android");
  native.find.mockResolvedValue({ devices: [] });
  native.checkUpdate.mockResolvedValue(undefined);
  native.get.mockResolvedValue({ value: null });
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  localStorage.clear();
  root = document.createElement("div");
  document.body.append(root);
  app = createApp((await import("../src/App.vue")).default);
  app.mount(root);
  await nextTick();
});

afterEach(() => {
  app.unmount();
  root.remove();
  vi.restoreAllMocks();
  localStorage.clear();
});

async function settle() {
  await new Promise((resolve) => setTimeout(resolve, 0));
  await nextTick();
  await nextTick();
}

async function click(text: string) {
  const button = [...root.querySelectorAll("button")].find((item) =>
    item.textContent?.includes(text),
  );
  expect(button, text).toBeDefined();
  button!.click();
  await settle();
}

function fields() {
  const inputs = root.querySelectorAll<HTMLInputElement>(".form-panel input");
  expect(inputs).toHaveLength(3);
  return { address: inputs[0]!, name: inputs[1]!, code: inputs[2]! };
}

function fill(input: HTMLInputElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function toggle() {
  return root.querySelector<HTMLButtonElement>(".code-toggle")!;
}

async function openPairing() {
  await click("设置");
  await click("电脑配对");
}

const scan = { address: "http://192.168.1.20:7337", code: "0123456789ab", expiresAt: Date.now() + 5 * 60 * 1000 };

it("shows a standalone pairing entry in settings", async () => {
  await click("设置");
  const entry = [...root.querySelectorAll(".list-row")].find((item) =>
    item.textContent?.includes("电脑配对"),
  );
  expect(entry).toBeDefined();
  (entry as HTMLButtonElement).click();
  await settle();
  expect(root.querySelector("h1")?.textContent).toBe("电脑配对");
  expect(root.textContent).toContain("扫码配对");
  expect(root.textContent).toContain("连接电脑");
});

it("hides the code by default and the eye button shows and hides it without submitting", async () => {
  await openPairing();
  const { code } = fields();
  expect(code.type).toBe("password");
  expect(toggle().getAttribute("aria-pressed")).toBe("false");
  expect(toggle().getAttribute("aria-label")).toBe("显示配对码");
  fill(code, "0123456789ab");
  await nextTick();
  toggle().click();
  await nextTick();
  expect(fields().code.type).toBe("text");
  expect(fields().code.value).toBe("0123456789ab");
  expect(toggle().getAttribute("aria-pressed")).toBe("true");
  expect(toggle().getAttribute("aria-label")).toBe("隐藏配对码");
  expect(toggle().type).toBe("button");
  toggle().click();
  await nextTick();
  expect(fields().code.type).toBe("password");
  expect(native.request).not.toHaveBeenCalled();
});

it("resets visibility when the app loses focus, is backgrounded, or the page is left", async () => {
  await openPairing();
  fill(fields().code, "0123456789ab");
  await nextTick();
  toggle().click();
  await nextTick();
  expect(fields().code.type).toBe("text");
  window.dispatchEvent(new Event("blur"));
  await nextTick();
  expect(fields().code.type).toBe("password");
  expect(fields().code.value).toBe("0123456789ab");

  toggle().click();
  await nextTick();
  expect(fields().code.type).toBe("text");
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  await nextTick();
  expect(fields().code.type).toBe("password");
  hidden.mockRestore();

  toggle().click();
  await nextTick();
  await click("设置");
  await click("电脑配对");
  expect(fields().code.type).toBe("password");
});

it("fills a scan as a draft, keeps the code, confirms the address, and only submits on connect", async () => {
  await openPairing();
  fill(fields().address, "old-pc");
  fill(fields().code, "stale");
  native.scanPairing.mockResolvedValueOnce(scan);
  await click("扫码配对");
  expect(native.scanPairing).toHaveBeenCalledTimes(1);
  const { address, code } = fields();
  expect(address.value).toBe(scan.address);
  expect(code.value).toBe(scan.code);
  expect(code.type).toBe("password");
  expect(root.textContent).toContain("请确认电脑地址");
  expect(root.textContent).toContain(scan.address);
  expect(root.textContent).not.toContain(scan.code);
  expect(native.request).not.toHaveBeenCalled();
  expect(native.get).not.toHaveBeenCalled();

  native.request.mockResolvedValue({ status: 401 });
  await click("配对并连接");
  expect(native.request).toHaveBeenCalledWith(
    expect.objectContaining({
      url: `${scan.address}/remote/v1/pair`,
      data: expect.objectContaining({ code: scan.code }),
    }),
  );
});

it("lets a scan replace a revealed code and hides it again", async () => {
  await openPairing();
  fill(fields().code, "manual");
  toggle().click();
  await nextTick();
  expect(fields().code.type).toBe("text");
  native.scanPairing.mockResolvedValueOnce(scan);
  await click("扫码配对");
  expect(fields().code.type).toBe("password");
  expect(fields().code.value).toBe(scan.code);
});

it("clears the scan confirmation when the address is edited or a discovered host is chosen", async () => {
  native.find.mockResolvedValue({ devices: [{ name: "Studio", address: "http://192.168.1.2:7337", network: "局域网" }] });
  await openPairing();
  native.scanPairing.mockResolvedValueOnce(scan);
  await click("扫码配对");
  expect(root.textContent).toContain("请确认电脑地址");
  fill(fields().address, "another-pc");
  await nextTick();
  expect(fields().code.value).toBe("");
  expect(root.textContent).not.toContain("请确认电脑地址");

  native.scanPairing.mockResolvedValueOnce(scan);
  await click("扫码配对");
  expect(fields().code.value).toBe(scan.code);
  await click("Studio");
  expect(fields().address.value).toBe("http://192.168.1.2:7337");
  expect(fields().code.value).toBe("");
  expect(root.textContent).not.toContain("请确认电脑地址");
});

it("offers a retry after a failed scan and recovers on the next attempt", async () => {
  await openPairing();
  native.scanPairing.mockRejectedValueOnce(new Error("cancelled"));
  await click("扫码配对");
  expect(root.textContent).toContain("扫码未完成或二维码无效");
  expect(fields().address.value).toBe("");
  expect(fields().code.value).toBe("");
  native.scanPairing.mockResolvedValueOnce(scan);
  await click("扫码配对");
  expect(native.scanPairing).toHaveBeenCalledTimes(2);
  expect(root.textContent).not.toContain("扫码未完成或二维码无效");
  expect(fields().code.value).toBe(scan.code);
});

it("ignores a scan that finishes after the user left the pairing page", async () => {
  await openPairing();
  let finish!: (value: typeof scan) => void;
  native.scanPairing.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  await click("扫码配对");
  await click("设置");
  finish(scan);
  await settle();
  await click("电脑配对");
  expect(fields().address.value).toBe("");
  expect(fields().code.value).toBe("");
  expect(root.textContent).not.toContain("请确认电脑地址");
});

it("keeps saved devices untouched by scanning and allows reconnecting them", async () => {
  const saved = { address: "http://192.168.1.9:7337", name: "Desk" };
  localStorage.setItem("orchester.devices", JSON.stringify([saved]));
  app.unmount();
  root.remove();
  root = document.createElement("div");
  document.body.append(root);
  app = createApp((await import("../src/App.vue")).default);
  app.mount(root);
  await settle();
  await openPairing();
  expect(root.textContent).toContain("Desk");
  native.scanPairing.mockResolvedValueOnce(scan);
  await click("扫码配对");
  expect(JSON.parse(localStorage.getItem("orchester.devices")!)).toEqual([saved]);
  expect(root.textContent).toContain("从本机移除");
});
