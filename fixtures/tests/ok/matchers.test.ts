import { describe, it, expect, vi, afterEach } from 'vitest'

const spy = vi.fn((x: number) => x * 2)

describe('spy matchers', () => {
  it('counts calls', () => {
    spy(1)
    spy(2)
    expect(spy).toHaveBeenCalled()
    expect(spy).toHaveBeenCalledTimes(2)
    expect(spy).toHaveBeenCalledWith(1)
    expect(spy).toHaveBeenLastCalledWith(2)
    expect(spy).not.toHaveBeenCalledWith(3)
  })
})

describe('shape matchers', () => {
  it('matches part of an object', () => {
    expect({ a: 1, b: { c: 2, d: 3 } }).toMatchObject({ b: { c: 2 } })
    expect([{ id: 'x' }]).toContainEqual({ id: 'x' })
    expect({ a: 1 }).toHaveProperty('a', 1)
  })

  it('accepts asymmetric descriptions', () => {
    expect({ id: 'a', n: 2 }).toEqual({ id: expect.any(String), n: expect.any(Number) })
    expect({ a: 1, b: 2 }).toMatchObject({ a: expect.anything() })
    expect('aetox runtime').toEqual(expect.stringContaining('runtime'))
  })
})

describe('settled promises', () => {
  it('names the reason a promise rejected with', async () => {
    await expect(Promise.reject(new Error('no gallery role'))).rejects.toThrow('no gallery role')
    await expect(Promise.resolve(1)).resolves.toBe(1)
  })
})

describe('globals', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('stubs a global for one test', () => {
    const g: any = globalThis
    vi.stubGlobal('AETOX_FIXTURE_GLOBAL', 41)
    expect(g.AETOX_FIXTURE_GLOBAL).toBe(41)
  })

  it('has taken the stub away again', () => {
    expect('AETOX_FIXTURE_GLOBAL' in globalThis).toBe(false)
  })
})
