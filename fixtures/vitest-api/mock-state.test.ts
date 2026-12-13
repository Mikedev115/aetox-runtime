// The rest of a mock's state, the fields a test reads to unpack a call:
// lastCall, contexts, instances, settledResults, invocationCallOrder.
// A spy missing any of them is a TypeError in the test, not a wrong answer.
import { describe, expect, it, vi } from 'vitest'

describe('mock state', () => {
  it('hands back the last call and where every call was bound', () => {
    const spy = vi.fn(function (this: unknown, a: number, b: string) {
      return a
    })
    const owner = { run: spy }
    owner.run(1, 'one')
    owner.run(2, 'two')

    expect(spy.mock.calls).toEqual([[1, 'one'], [2, 'two']])
    expect(spy.mock.lastCall).toEqual([2, 'two'])
    expect(spy.mock.contexts).toHaveLength(2)
    expect(spy.mock.contexts[1]).toBe(owner)
    expect(spy.mock.instances[1]).toBe(owner)
    expect(spy.mock.results.map((r) => r.value)).toEqual([1, 2])
    expect(spy.mock.settledResults.map((r) => r.value)).toEqual([1, 2])
    expect(spy.mock.invocationCallOrder).toHaveLength(2)
    expect(spy.mock.invocationCallOrder[0]).toBeLessThan(spy.mock.invocationCallOrder[1])
  })

  it('settles a promise result when the promise does, and clears every list', async () => {
    const spy = vi.fn(async (n: number) => n * 2)
    const answer = spy(21)
    // Incomplete until the promise settles; the value is there once it does.
    expect(spy.mock.settledResults[0].type).toBe('incomplete')
    await answer
    await Promise.resolve()
    expect(spy.mock.settledResults[0]).toEqual({ type: 'fulfilled', value: 42 })

    spy.mockClear()
    expect(spy.mock.calls).toEqual([])
    expect(spy.mock.contexts).toEqual([])
    expect(spy.mock.instances).toEqual([])
    expect(spy.mock.results).toEqual([])
    expect(spy.mock.settledResults).toEqual([])
    expect(spy.mock.invocationCallOrder).toEqual([])
    expect(spy.mock.lastCall).toBeUndefined()

    const failing = vi.fn(async () => {
      throw new Error('no')
    })
    await failing().catch(() => {})
    await Promise.resolve()
    expect(failing.mock.settledResults[0].type).toBe('rejected')
    expect((failing.mock.settledResults[0].value as Error).message).toBe('no')
  })
})
