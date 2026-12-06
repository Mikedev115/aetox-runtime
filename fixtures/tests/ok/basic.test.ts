import { describe, it, expect, beforeEach } from 'vitest'

let count = 0

describe('math', () => {
  beforeEach(() => {
    count++
  })

  it('adds', () => {
    expect(1 + 1).toBe(2)
  })

  it('runs the hook before each test', () => {
    expect(count).toBeGreaterThan(1)
  })
})

describe('strings', () => {
  it('equals deeply', () => {
    expect({ a: [1, 2], b: 'x' }).toEqual({ a: [1, 2], b: 'x' })
  })

  it('contains and matches', () => {
    expect('aetox runtime').toContain('runtime')
    expect('aetox runtime').toMatch(/^aetox/)
  })

  it('throws where it should', () => {
    expect(() => {
      throw new Error('boom')
    }).toThrow('boom')
  })

  it('supports .not', () => {
    expect(1).not.toBe(2)
  })
})

describe('async', () => {
  it('awaits a promise', async () => {
    const v = await Promise.resolve(7)
    expect(v).toBe(7)
  })
})
