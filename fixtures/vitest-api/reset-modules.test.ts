// vi.resetModules: a module re-imported inside one file is evaluated again.
//
// The behaviour, from vitest 4.1.12's own source: `resetModules` walks
// idToModuleMap and marks every node but its own dist/ chunks unevaluated
// (chunks/utils.BX5Fg8C4.js:29-43), and `vi.resetModules()` answers the api
// object (chunks/test.DNmyFkvJ.js:3654-3657), so the call is synchronous and
// chainable. The next import() of a specifier runs that file's top level again.
//
// A test that DOES NOT reset must still get the module it already had: the
// cache is node's, and only the call empties it.
import { describe, it, expect, vi } from 'vitest'

const store = globalThis as any

describe('vi.resetModules', () => {
  it('evaluates a module again after the call, so its state starts over', async () => {
    store.__resetStore = 'white'
    store.__resetBoots = 0
    // Start from a file that has not run: the same shape providerPins.test.ts
    // uses, a reset before the import it is about.
    vi.resetModules()

    const first = await import('./reset-prefs.ts')
    expect(first.customer).toBe('white')
    expect(first.boots).toBe(1)

    // What the file reads has changed. Without a reset nothing would see it.
    store.__resetStore = 'colour'
    vi.resetModules()

    const bornFirst = first.born
    const again = await import('./reset-prefs.ts')
    expect(again.customer).toBe('colour') // the file ran again…
    expect(again.boots).toBe(2) // …and its module scope with it
    expect(again.born).not.toBe(bornFirst) // a module scope built from scratch
    // The namespace object itself is not compared: a bundle hands back one
    // exports object per module however many times it is evaluated (esbuild's
    // `state_exports`), while vitest answers a new one. What a test can rely on
    // — and what is asserted above — is that the module's state starts over.
  })

  it('leaves the cache alone when it is not called', async () => {
    const first = await import('./reset-prefs.ts')
    const boots = first.boots
    const customer = first.customer
    // What the file would read differently, if it were read again at all.
    store.__resetStore = 'black'
    const again = await import('./reset-prefs.ts')
    expect(again).toBe(first) // one file, evaluated once
    expect(again.boots).toBe(boots) // its top level did not run a second time
    expect(again.customer).toBe(customer) // and it still reads what it read then
  })

  it('answers the api object, so a call can be chained', () => {
    expect(vi.resetModules()).toBe(vi)
  })

  // The runtime's own modules are not the project's: a node: module has to
  // answer the same namespace after a reset, or every later import re-runs it.
  it('keeps a node: module the same across a reset', async () => {
    const before = await import('node:fs')
    vi.resetModules()
    const after = await import('node:fs')
    expect(after).toBe(before)
    expect(typeof after.readFileSync).toBe('function')
  })
})
