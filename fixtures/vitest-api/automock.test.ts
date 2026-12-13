// vi.mock with no factory: every export is a spy, and it is the SAME
// spy for the whole file. What vitest 4.1.12 does there, read from its source
// (@vitest/mocker/dist/chunk-automock.js:396-522): the real module's body is
// kept, its export statements are rewritten into one namespace object, and that
// object goes through mockObject, which turns each function into a spy
// (dist/index.js:79-107), turns an exported object into an object of spies
// (:101-109), empties an exported array (:60-63) and keeps a plain value as it
// is (:80-83). The module is therefore EXECUTED — `boots` below is 1, not a
// spy — and this file's double is built the same way: the export names come
// from esbuild (internal/bundle/mocks.go Automocks), the values from importing
// the module once.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import main, { alpha, beta, boots, gamma, shape } from './automock-shape'
import * as ns from './automock-shape'
import { borrowed } from './automock-sub/borrow'

vi.mock('./automock-shape')

describe('vi.mock without a factory', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('hands out one spy per function export, the same one on every read', () => {
    expect(vi.isMockFunction(alpha)).toBe(true)
    expect(vi.isMockFunction(beta)).toBe(true)
    expect(vi.isMockFunction(gamma)).toBe(true)
    expect(vi.isMockFunction(main)).toBe(true)
    // A namespace import sees the same spies the named imports bind.
    expect(ns.alpha).toBe(alpha)
    expect(ns.beta).toBe(beta)
    expect(ns.default).toBe(main)
  })

  it('turns the default export into a spy of its own', () => {
    expect(vi.isMockFunction(ns.default)).toBe(true)
    expect(ns.default).toBe(main)
  })

  it('records the calls, and mockClear empties the record', () => {
    alpha('one')
    alpha('two')
    expect(alpha).toHaveBeenCalledTimes(2)
    expect(vi.mocked(alpha).mock.calls).toEqual([['one'], ['two']])

    vi.mocked(alpha).mockClear()
    expect(alpha).not.toHaveBeenCalled()
    expect(vi.mocked(alpha).mock.calls).toEqual([])

    // The spy survived the clear: the next call is recorded on the same one.
    alpha('three')
    expect(vi.mocked(alpha).mock.calls).toEqual([['three']])
  })

  it('answers what mockReturnValue and mockImplementation were given', () => {
    vi.mocked(beta).mockReturnValue(7)
    expect(beta()).toBe(7)

    const impl = () => 'set'
    vi.mocked(gamma).mockImplementation(impl)
    expect(vi.mocked(gamma).getMockImplementation()).toBe(impl)
    expect(gamma()).toBe('set')
    // A spy with nothing set runs no implementation and answers undefined: the
    // value is not borrowed from the real function.
    expect(alpha('x')).toBe(undefined)
  })

  it('keeps a value that is not a function, and mocks an exported object member by member', () => {
    // Looking like vitest here is the point: a automocked module is run, not
    // guessed at, so a constant still answers its own value...
    expect(boots).toBe(1)
    // ...and an exported object keeps its shape, with each function in it a spy.
    expect(shape.count).toBe(1)
    expect(vi.isMockFunction(shape.bump)).toBe(true)
    expect(shape.bump()).toBe(undefined)
  })

  it('answers one module, however the specifier is written', () => {
    // automock-sub/borrow.ts imports '../automock-shape' and this file imports
    // './automock-shape': one file, two spellings. vitest resolves them to one
    // module and so hands back one spy; a bundle that keyed its double by the
    // specifier text would hand back two, and the test would hold a spy nobody
    // calls.
    expect(borrowed).toBe(alpha)
    borrowed('via another file')
    expect(vi.mocked(alpha).mock.calls).toEqual([['via another file']])
  })

  it('names every export of the real module, not only the ones imported here', () => {
    // `shape` is here because the module exports it, not because a line above
    // asked for it: a bundle cannot add a binding later, so the names have to
    // be known before it is built.
    expect(Object.keys(ns).sort()).toEqual(['alpha', 'beta', 'boots', 'default', 'gamma', 'shape'])
  })
})
