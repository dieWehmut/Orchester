import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'
import { describe, expect, it } from 'vitest'

const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8')

describe('Android 11 HTML compatibility', () => {
  it('installs WeakRef primitives before the application module', () => {
    const moduleIndex = html.indexOf('<script type="module"')
    const inline = /<script>([\s\S]*?)<\/script>/.exec(html)
    expect(inline).not.toBeNull()
    expect(html.indexOf('<script>')).toBeLessThan(moduleIndex)

    const context: Record<string, unknown> = {
      WeakRef: undefined,
      FinalizationRegistry: undefined,
    }
    context.globalThis = context
    runInNewContext(inline![1]!, context)

    const target = { alive: true }
    const WeakRef = context.WeakRef as new (value: object) => { deref(): unknown }
    const FinalizationRegistry = context.FinalizationRegistry as new (
      callback: (value: unknown) => void
    ) => { register(target: object, value: unknown, token?: object): void; unregister(token: object): void }

    expect(new WeakRef(target).deref()).toBe(target)
    expect(() => new FinalizationRegistry(() => {}).register(target, 'held', target)).not.toThrow()
  })
})
