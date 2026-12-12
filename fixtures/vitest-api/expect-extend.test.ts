// expect.extend is the call @testing-library/jest-dom makes at load time. These
// assertions follow what the source does (@vitest/expect/dist/index.js:1821-
// 1949): the matcher is called with the actual value and its own arguments,
// `this` carries isNot/equals/utils, and its { pass, message } is inverted for
// .not.
import { describe, expect, it } from 'vitest'

expect.extend({
  toBeFortyTwo(received: number) {
    return {
      pass: received === 42,
      message: () =>
        this.utils.matcherHint(
          `${this.isNot ? '.not' : ''}.toBeFortyTwo`,
          'received',
          '',
        ) + '\n\nReceived: ' + this.utils.printReceived(received),
    }
  },
  toHaveSameShape(received: unknown, want: unknown) {
    return { pass: this.equals(received, want), message: () => 'shapes differ' }
  },
  async toSettleTo(received: Promise<number>, want: number) {
    const value = await received
    return { pass: value === want, message: () => 'settled to ' + value }
  },
})

describe('expect.extend', () => {
  it('passes a custom matcher and inverts it under .not', () => {
    expect(42).toBeFortyTwo()
    expect(41).not.toBeFortyTwo()
  })

  it("throws the matcher's own message, naming .not when negated", () => {
    expect(() => expect(41).toBeFortyTwo()).toThrow(/expect\(received\)\.toBeFortyTwo\(\)/)
    expect(() => expect(42).not.toBeFortyTwo()).toThrow(/expect\(received\)\.not\.toBeFortyTwo\(\)/)
  })

  it('hands the matcher this.equals and this.isNot', () => {
    expect({ a: [1, 2] }).toHaveSameShape({ a: [1, 2] })
    expect({ a: [1, 2] }).not.toHaveSameShape({ a: [1, 3] })
  })

  it('awaits a matcher that returns a promise', async () => {
    await expect(Promise.resolve(7)).toSettleTo(7)
    await expect(Promise.resolve(7)).not.toSettleTo(8)
  })

  it('installs the asymmetric form expect.<name>()', () => {
    expect([42]).toEqual([expect.toBeFortyTwo()])
    expect([41]).not.toEqual([expect.toBeFortyTwo()])
  })
})
