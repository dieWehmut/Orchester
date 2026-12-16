import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'

test('native windows stay opaque when compositor effects are unavailable', async () => {
  for (const file of ['tauri.conf.json', 'tauri.macos.conf.json']) {
    const config = JSON.parse(await readFile(new URL(`../src-tauri/${file}`, import.meta.url), 'utf8'))
    const window = config.app.windows[0]
    assert.equal(window.transparent, false)
    assert.equal(window.backgroundColor, '#101010')
    assert.equal(window.windowEffects, undefined)
  }
})

test('every platform config leaves window creation to the embedded runtime', async () => {
  for (const file of ['tauri.conf.json', 'tauri.macos.conf.json']) {
    const config = JSON.parse(await readFile(new URL(`../src-tauri/${file}`, import.meta.url), 'utf8'))
    assert.ok(Array.isArray(config.app.windows) && config.app.windows.length > 0, `${file} must declare windows`)
    for (const window of config.app.windows) {
      assert.equal(window.create, false, `${file} would auto-create ${window.label}`)
    }
  }
})

test('tauri dev loads the configured Vite devUrl instead of the gitignored web dist', async () => {
  const config = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
  const runtime = await readFile(new URL('../src-tauri/src/runtime.rs', import.meta.url), 'utf8')
  const lib = await readFile(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  assert.equal(config.build.devUrl, 'http://127.0.0.1:4173')
  assert.doesNotMatch(runtime, /web\/dist/)
  assert.match(runtime, /fn dev_frontend_url/)
  assert.match(runtime, /fn dev_api_bridge_script/)
  assert.match(lib, /dev_frontend_url\(app\.config\(\)\.build\.dev_url/)
  assert.match(lib, /EmbeddedServer::start_for_dev/)
  assert.match(lib, /initialization_script/)
  assert.match(lib, /runtime::window_capability\(&frontend_origin\)/)
  assert.match(lib, /runtime::navigation_allowed\(&frontend_origin/)
})

test('macOS overlay preserves native traffic lights within the 38px titlebar', async () => {
  const base = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
  let platform = {}
  try {
    platform = JSON.parse(await readFile(new URL('../src-tauri/tauri.macos.conf.json', import.meta.url), 'utf8'))
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
  const window = (platform.app?.windows ?? base.app.windows)[0]
  assert.equal(window.label, 'main')
  assert.equal(window.create, false)
  assert.equal(window.titleBarStyle, 'Overlay')
  assert.equal(window.decorations, true)
  assert.equal(window.hiddenTitle, true)
  assert.deepEqual(window.trafficLightPosition, { x: 12, y: 12 })
  assert.equal(window.devtools, false)
})
