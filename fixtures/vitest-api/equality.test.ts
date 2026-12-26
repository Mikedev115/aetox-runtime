// What `toEqual` and its kin say about values that have no keys of their own, and
// what `toThrow` takes. Every line holds under vitest 4.1.12 too.
import { describe, expect, it } from 'vitest'

class Denied extends Error {
  constructor(readonly code: string) { super(code) }
}
const differ = (a: unknown, b: unknown) => {
  expect(a).not.toEqual(b)
  expect({ in: [a] }).not.toEqual({ in: [b] })
}

describe('values without keys', () => {
  it('tells two sets, maps, dates, patterns and errors apart', () => {
    differ(new Set([1]), new Set([2]))
    differ(new Map([['a', 1]]), new Map([['a', 2]]))
    differ(new Date(1), new Date(2))
    differ(/a/g, /a/i)
    differ(new Error('a'), new Error('b'))
    differ(new Denied('offline'), new Denied('unauthorized'))
    differ(new URL('https://a.test/x'), new URL('https://a.test/y'))
    differ(new Uint8Array([1, 2]), new Uint8Array([1, 3]))
    differ([], {})
  })
  it('and takes equal ones as equal, in any order for a set', () => {
    expect(new Set([{ a: 1 }, { b: 2 }])).toEqual(new Set([{ b: 2 }, { a: 1 }]))
    expect(new Map([[{ k: 1 }, [1]]])).toEqual(new Map([[{ k: 1 }, [1]]]))
    expect(new Date(5)).toEqual(new Date(5))
    expect(new Denied('offline')).toEqual(new Denied('offline'))
    expect(new Uint8Array([1, 2])).toEqual(new Uint8Array([1, 2]))
    const a: Record<string, unknown> = { n: 1 }, b: Record<string, unknown> = { n: 1 }
    a.self = a; b.self = b
    expect(a).toEqual(b)
  })
  it('toStrictEqual counts a key that is undefined, and the class', () => {
    expect({ a: 1, b: undefined }).toEqual({ a: 1 })
    expect({ a: 1, b: undefined }).not.toStrictEqual({ a: 1 })
    class P { x = 1 }
    expect(new P()).toEqual({ x: 1 })
    expect(new P()).not.toStrictEqual({ x: 1 })
  })
  it('toMatchObject compares a date and needs the key', () => {
    expect({ at: new Date(1), b: 2 }).toMatchObject({ at: new Date(1) })
    expect({ at: new Date(1) }).not.toMatchObject({ at: new Date(2) })
    expect({}).not.toMatchObject({ a: undefined })
  })
  it('toContain wants the item itself', () => {
    const one = { a: 1 }
    expect([one]).toContain(one)
    expect([one]).not.toContain({ a: 1 })
    expect([one]).toContainEqual({ a: 1 })
  })
})

describe('toThrow', () => {
  const run = () => { throw new Denied('invalid_request') }
  it('takes a class, a message, a pattern and an error', async () => {
    expect(run).toThrow(Denied)
    expect(run).toThrow(Error)
    expect(run).not.toThrow(TypeError)
    expect(run).toThrow('invalid')
    expect(run).toThrow(/^invalid_/)
    expect(run).toThrow(new Denied('invalid_request'))
    expect(run).not.toThrow(new Denied('other'))
    expect(() => {}).not.toThrow(Denied)
    await expect(Promise.reject(new Denied('x'))).rejects.toThrow(Denied)
    await expect(Promise.reject(new Denied('x'))).rejects.toEqual(new Denied('x'))
  })
})
