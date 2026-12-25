// A vi.mock factory that gives the test file's own variables new values: a hook it
// was handed, a count. The factory runs in a module of its own (bundle/scopes.rs).
import { expect, it, vi } from 'vitest'
import { start } from './mock-writes-target'

let handed: (() => void) | null = null
let calls = 0
var seen: string[] = []

vi.mock('./mock-writes-target', () => ({
  start: (hook: () => void) => { handed = hook; calls++; seen = [...seen, 'start'] },
}))

it('sees what the factory wrote', () => {
  const hook = vi.fn()
  start(hook)
  start(hook)
  expect(handed).toBe(hook)
  expect(calls).toBe(2)
  expect(seen).toEqual(['start', 'start'])
})
