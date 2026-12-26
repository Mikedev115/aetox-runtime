import { describe, expect, it } from 'vitest'

// What a suite is told holds for the tests in it.
describe('slow', { timeout: 6_000, retry: 2 }, () => {
  let tries = 0
  it('waits past the usual five seconds only when asked', async () => {
    tries++
    if (tries < 3) throw new Error('not yet')
    expect(tries).toBe(3)
  })
  describe('inside', () => {
    let more = 0
    it('and one level down', () => {
      if (++more < 2) throw new Error('not yet')
    })
  })
})

it('retry counts anew for each', { retry: 1 }, () => {
  expect(1).toBe(1)
})

it('the value of a promise threw nothing', async () => {
  await expect(Promise.resolve({ a: 1 })).resolves.not.toThrow()
  await expect(Promise.reject(new Error('no'))).rejects.not.toThrow('yes')
})
