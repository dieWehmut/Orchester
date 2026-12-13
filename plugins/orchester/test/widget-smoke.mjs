// Opt-in: NODE_PATH=<directory containing playwright> node --test plugins/orchester/test/widget-smoke.mjs
// A sandboxed MCP Apps iframe and a fake parent. No desktop, network or ChatGPT account.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { test } from 'node:test';

const { chromium } = createRequire(import.meta.url)('playwright');
const html = readFileSync(new URL('../model-picker.html', import.meta.url), 'utf8');
const custom = { provider: 'orchester', model: 'custom-v1', label: '自定义模型', detail: '测试', available: true };
const official = { provider: 'openai', model: 'gpt-test', label: 'GPT Test', detail: 'OpenAI', available: true };

test('sandboxed picker polls only for data and opens one chat per explicit click', { timeout: 20000 }, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 520, height: 650 }, offline: true });
  page.setDefaultTimeout(4000);
  const issues = [];
  page.on('pageerror', e => issues.push(e.message));
  page.on('console', m => { if (['warning', 'error'].includes(m.type())) issues.push(m.text()); });
  await page.clock.install({ time: new Date('2026-01-01T00:00:00Z') });
  await page.clock.pauseAt(new Date('2026-01-01T00:01:00Z'));
  await page.setContent('<iframe sandbox="allow-scripts" style="width:100%;border:0"></iframe>');
  await page.evaluate(({ html, models }) => {
    const frame = document.querySelector('iframe');
    window.send = message => frame.contentWindow.postMessage({ jsonrpc: '2.0', ...message }, '*');
    window.messages = [];
    window.calls = [];
    addEventListener('message', ({ data }) => {
      messages.push(data);
      if (data.method === 'ui/initialize') {
        send({ id: data.id, result: { protocolVersion: '2026-01-26',
          hostContext: { theme: 'light' }, hostCapabilities: { serverTools: {} } } });
      } else if (data.method === 'ui/notifications/initialized') {
        send({ method: 'ui/notifications/tool-result', params: { structuredContent: { models } } });
      } else if (data.method === 'ui/notifications/size-changed') {
        frame.height = data.params.height;
      } else if (data.method === 'tools/call') {
        calls.push(data);
      }
    });
    frame.srcdoc = html;
  }, { html, models: [official, custom, { ...custom, model: 'off', label: 'Offline', available: false }] });

  const view = page.frameLocator('iframe');
  const open = view.getByRole('button', { name: '在 ChatGPT 中新建' });
  const refresh = view.getByRole('button', { name: '立即刷新' });
  const count = () => page.evaluate(() => calls.length);
  const call = async index => {
    await page.waitForFunction(n => calls.length > n, index);
    return page.evaluate(n => calls[n].params, index);
  };
  const reply = result => page.evaluate(result => send({ id: calls.at(-1).id, result }), result);
  const advance = ms => page.clock.fastForward(ms);
  const setVisible = async visible => {
    await page.locator('iframe').evaluate((frame, on) => {
      frame.style.transform = on ? '' : 'translateY(200vh)';
    }, visible);
    await view.locator('body').evaluate((body, on) => new Promise(resolve => {
      const observer = new IntersectionObserver(([entry]) => {
        if (entry.isIntersecting === on) {
          observer.disconnect();
          resolve();
        }
      });
      observer.observe(body);
    }), visible);
  };

  await view.getByRole('heading', { name: '选择模型' }).waitFor();
  await view.getByText('自定义模型').waitFor();
  assert.equal(await view.locator('title').textContent(), '选择模型 · Orchester');
  assert.deepEqual(await view.locator('h2').allTextContents(), ['Orchester 自定义', '官方 GPT']);
  assert.equal(await open.isDisabled(), true);
  assert.ok(await view.getByRole('radio', { name: /Offline/ }).isDisabled());
  await view.getByText('自定义模型').click();
  assert.ok(await open.isEnabled());
  await open.evaluate(button => button.click()); // Untrusted synthetic click.
  await advance(2999);
  assert.equal(await count(), 0);
  await advance(1);
  const poll = { name: 'refresh_model_picker', arguments: {} };
  assert.deepEqual(await call(0), poll);
  await advance(3000);
  assert.equal(await count(), 1, 'polls must not overlap');

  const many = Array.from({ length: 80 }, (_, i) => ({ ...custom, model: 'id-' + i, label: '模型 ' + i }));
  await reply({ content: [{ type: 'text', text: JSON.stringify({ models: [...many, official] }) }] });
  await view.getByText(/所选模型已失效/).waitFor();
  assert.ok(await open.isDisabled());
  await page.setViewportSize({ width: 340, height: 650 });
  await page.evaluate(() => send({ method: 'ui/notifications/host-context-changed', params: { theme: 'dark' } }));
  await view.getByText('GPT Test').click();
  assert.equal(await view.locator('html').evaluate(el => el.style.colorScheme), 'dark');
  const menu = view.getByRole('radiogroup');
  const scroll = await menu.evaluate(el => el.scrollTop);
  assert.ok(scroll > 0);
  assert.ok(await menu.evaluate(el => el.scrollWidth === el.clientWidth));
  await refresh.click();
  assert.deepEqual(await call(1), poll);
  await reply({ structuredContent: { models: [...many, official] } });
  await view.locator('#refresh:enabled').waitFor();
  assert.equal(await menu.evaluate(el => el.scrollTop), scroll);
  await open.click();
  assert.deepEqual(await call(2), { name: 'open_model_chat', arguments: { provider: 'openai', model: 'gpt-test' } });
  assert.ok(await open.isDisabled());
  await advance(6000);
  assert.equal(await count(), 3);
  await reply({ isError: true, structuredContent: { error: 'codex_unavailable' } });
  await view.getByText(/无法打开 ChatGPT/).waitFor();
  assert.ok(await open.isDisabled());

  await advance(3000);
  assert.deepEqual(await call(3), poll);
  await reply({ structuredContent: { models: [custom] } });
  await view.getByText('自定义模型').click();
  await open.click();
  assert.deepEqual(await call(4), { name: 'open_model_chat', arguments: { provider: 'orchester', model: 'custom-v1' } });
  await reply({ structuredContent: { opened: true, threadId: 'test' } });
  await view.getByText('已在 ChatGPT 中新建聊天。').waitFor();
  assert.ok(await open.isDisabled());

  await setVisible(false);
  await advance(9000);
  assert.equal(await count(), 5);
  await setVisible(true);
  assert.deepEqual(await call(5), poll);
  await reply({ structuredContent: { models: [custom] } });
  await view.locator('#refresh:enabled').waitFor();
  await view.getByText('自定义模型').click();
  await open.click();
  assert.equal((await call(6)).name, 'open_model_chat');
  await page.evaluate(() => send({ id: calls.at(-1).id, error: { code: -32000, message: 'private approval details' } }));
  await view.getByText(/未确认新建结果/).waitFor();
  assert.doesNotMatch(await view.locator('body').textContent(), /private/);
  assert.ok(await open.isDisabled());
  await advance(3000);
  assert.deepEqual(await call(7), poll);
  await page.evaluate(() => send({ id: 'end', method: 'ui/resource-teardown' }));
  await page.waitForFunction(() => messages.some(m => m.id === 'end' && m.result));
  await advance(9000);
  assert.equal(await count(), 8);
  const methods = await page.evaluate(() => Array.from(new Set(messages.map(m => m.method).filter(Boolean))));
  assert.deepEqual(methods, ['ui/initialize', 'ui/notifications/initialized', 'ui/notifications/size-changed', 'tools/call']);
  assert.deepEqual(issues, []);
});
