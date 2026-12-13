// @vitest-environment node
//
// `navigator` in a file that runs with NO page.
//
// Node has had the global since v21 (doc/api/globals.md:743-752), and the way a
// test uses it is to spread it before replacing one field:
//
//   vi.stubGlobal('navigator', { ...navigator, mediaDevices: { … } })
//
// which is what `desktop/frontend/src/test/audioDevices.test.ts:29-32` does —
// and what fails, at `...navigator`, on a host that has no `navigator` at all.
//
// The shape asserted here is lib/internal/navigator.js:81-158 read against the
// version this runtime answers as (22.22.1, rust/src/native.rs:294): five
// enumerable getters on `Navigator.prototype` — hardwareConcurrency, language,
// languages, userAgent, platform (enumerable there, and NOT own: a spread
// copies none of them, which is Node's own answer) — one instance, installed on
// globalThis as an enumerable, configurable accessor with no setter
// (internal/process/pre_execution.js:453-462, internal/util.js:700-741), and a
// `Navigator` global whose constructor refuses to be called. `locks` is NOT
// here: it arrives in v24.5.0 (doc/api/globals.md:810-814), so it is the one
// name this file asserts absent, and a bump of NODE_VERSION past 24 should make
// that assertion fail on purpose.
//
// Every value is the machine's own, never a constant: the version out of
// `process.version` (navigator.js:137-140), the locale out of ICU
// (navigator.js:116-124), the processors and the arch out of the host's os table
// (navigator.js:100-103, 145-147 through node's `getAvailableParallelism`).
import { describe, expect, it, vi } from 'vitest'
import os from 'node:os'

const NAMES = ['hardwareConcurrency', 'language', 'languages', 'userAgent', 'platform']

// navigator.js:41-79 — the browser's spelling of the pair, which is what a
// user-agent-sniffing page reads. Spelled here from `process`, so this file
// holds the runtime to the host it is actually on.
function expectedPlatform(): string {
  const arch = process.arch
  switch (process.platform) {
    case 'darwin':
      return 'MacIntel'
    case 'win32':
      return 'Win32'
    case 'linux':
      if (arch === 'ia32') return 'Linux i686'
      if (arch === 'x64') return 'Linux x86_64'
      return `Linux ${arch}`
    case 'freebsd':
      if (arch === 'ia32') return 'FreeBSD i386'
      if (arch === 'x64') return 'FreeBSD amd64'
      return `FreeBSD ${arch}`
    case 'openbsd':
      if (arch === 'ia32') return 'OpenBSD i386'
      if (arch === 'x64') return 'OpenBSD amd64'
      return `OpenBSD ${arch}`
    case 'sunos':
      if (arch === 'ia32') return 'SunOS i86pc'
      return `SunOS ${arch}`
    case 'aix':
      return 'AIX'
    default:
      return process.platform.charAt(0).toUpperCase() + process.platform.slice(1) + ' ' + arch
  }
}

describe('navigator in a node environment', () => {
  it('is an object, and spreads — to nothing of its own, exactly as Node does', () => {
    expect(typeof navigator).toBe('object')
    // The five live on the PROTOTYPE, so a spread (own enumerable only) copies
    // none of them, and `{ ...navigator, mediaDevices }` is `{ mediaDevices }` —
    // which is what real Node answers, measured there: `{...navigator}` is `{}`,
    // `Object.keys(navigator)` is `[]`, and `for…in` is where the five show up.
    // The spread that used to throw is the whole point: the object exists now.
    expect({ ...navigator }).toEqual({})
    expect(Object.keys(navigator)).toEqual([])
    const walked: string[] = []
    for (const key in navigator) walked.push(key)
    expect(walked).toEqual(NAMES)
    expect('locks' in navigator).toBe(false)
  })

  it('answers this machine, not a constant', () => {
    expect(navigator.userAgent).toBe(`Node.js/${process.version.slice(1).split('.')[0]}`)
    expect(navigator.hardwareConcurrency).toBe(os.availableParallelism())
    expect(navigator.hardwareConcurrency).toBeGreaterThanOrEqual(1)
    expect(navigator.platform).toBe(expectedPlatform())

    expect(typeof navigator.language).toBe('string')
    expect(navigator.language).toMatch(/^[a-z]{2,3}(-[A-Za-z0-9]{2,8})*$/)
    // One frozen array of the one language (navigator.js:129-132).
    expect(navigator.languages).toEqual([navigator.language])
    expect(Object.isFrozen(navigator.languages)).toBe(true)
  })

  it('is installed the way Node installs it: a configurable getter with no setter', () => {
    const d = Object.getOwnPropertyDescriptor(globalThis, 'navigator')!
    expect(typeof d.get).toBe('function')
    expect(d.set).toBeUndefined()
    expect(d.enumerable).toBe(true)
    // Configurable is what lets a DOM environment and vi.stubGlobal replace it.
    expect(d.configurable).toBe(true)
  })

  it('comes from a Navigator class that refuses to be constructed', () => {
    expect(navigator).toBeInstanceOf(Navigator)
    expect(Object.getOwnPropertyNames(Object.getPrototypeOf(navigator))).toEqual([
      'constructor',
      ...NAMES,
    ])
    let err: { name?: string; code?: string } | undefined
    try {
      new (Navigator as unknown as new () => object)()
    } catch (e) {
      err = e as { name?: string; code?: string }
    }
    expect(err).toBeDefined()
    expect(err!.name).toBe('TypeError')
    expect(err!.code).toBe('ERR_ILLEGAL_CONSTRUCTOR')
  })

  it('is stubbed by vi.stubGlobal and handed back by vi.unstubAllGlobals', () => {
    const original = navigator
    const getUserMedia = async () => ({}) as never
    vi.stubGlobal('navigator', { ...navigator, mediaDevices: { getUserMedia, enumerateDevices: async () => [] } })

    expect(globalThis.navigator).not.toBe(original)
    expect(typeof (navigator as unknown as { mediaDevices: unknown }).mediaDevices).toBe('object')

    vi.unstubAllGlobals()
    // The same object, through the same descriptor: not a copy, not a plain value.
    expect(globalThis.navigator).toBe(original)
    expect(navigator.userAgent).toBe(`Node.js/${process.version.slice(1).split('.')[0]}`)
    const walked: string[] = []
    for (const key in navigator) walked.push(key)
    expect(walked).toEqual(NAMES)
    const d = Object.getOwnPropertyDescriptor(globalThis, 'navigator')!
    expect(d.set).toBeUndefined()
  })
})
