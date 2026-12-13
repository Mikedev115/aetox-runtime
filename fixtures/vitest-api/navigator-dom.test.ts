// @vitest-environment jsdom
//
// The other half of the pair, and the reason the host's `navigator` may not
// simply be installed everywhere: a file WITH a page must see the page's
// navigator, because that is the object the page's own code compares against
// (`navigator === window.navigator`) and because a media or clipboard test is
// written against the library's answer, not the host's.
//
// internal/tests/dom.mjs:50-64 installs every name the window owns onto the
// global object with a getter, a setter and `configurable: true` — the host's
// `navigator` has to be configurable for that defineProperty to land, and after
// it the window's answer must be the one a test reads. This file is that
// assertion: 'jsdom' in the user agent and not 'Node.js/', the identity with
// `window.navigator`, and the window's navigator back again after a stub.
//
// Run it with --dom=auto (or --dom=always): the docblock names the environment
// and the library comes from the project's node_modules.
import { describe, expect, it, vi } from 'vitest'

const HOST_UA = /^Node\.js\//

describe('navigator in a file with a page', () => {
  it('is the window’s navigator, not the host’s', () => {
    expect(navigator).toBe(window.navigator)
    expect(globalThis.navigator).toBe(window.navigator)
    // The library's own user agent, which is how a page knows what it is in —
    // and the opposite of the 'Node.js/22' the host answers.
    expect(navigator.userAgent).toContain('jsdom')
    expect(navigator.userAgent).not.toMatch(HOST_UA)
    expect(navigator).toBeInstanceOf(window.Navigator)
  })

  it('comes back as the window’s after vi.unstubAllGlobals', () => {
    const pageNavigator = window.navigator
    vi.stubGlobal('navigator', { ...navigator, mediaDevices: { getUserMedia: async () => ({}) } })
    expect(globalThis.navigator).not.toBe(pageNavigator)
    expect((navigator as unknown as { mediaDevices: unknown }).mediaDevices).toBeDefined()

    vi.unstubAllGlobals()
    expect(globalThis.navigator).toBe(pageNavigator)
    expect(navigator.userAgent).toContain('jsdom')
    expect(navigator.userAgent).not.toMatch(HOST_UA)
  })
})
