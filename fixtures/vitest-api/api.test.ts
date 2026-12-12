// The six calls the Aetox suite makes, each assertion taken from what vitest's
// own source does (docs/notes/2026-12-12-vitest-api-read-from-source.md). Run on
// node's vitest and on aetox-rt, the same lines must pass both times.
import { describe, it, expect, vi } from 'vitest'

describe('vi mock management', () => {
  it('clearAllMocks empties every mock call history and keeps the implementation', () => {
    const a = vi.fn()
    const b = vi.fn(() => 2)
    a(1)
    b()
    expect(a).toHaveBeenCalledTimes(1)
    vi.clearAllMocks()
    expect(a).toHaveBeenCalledTimes(0)
    expect(b).toHaveBeenCalledTimes(0)
    expect(b()).toBe(2)
  })

  it('resetAllMocks clears the calls and keeps the implementation it was built with', () => {
    const m = vi.fn(() => 7)
    expect(m()).toBe(7)
    vi.resetAllMocks()
    expect(m).toHaveBeenCalledTimes(0)
    // Measured on vitest 4.1.12: the call answers 7 again, it is not dropped.
    expect(m()).toBe(7)
  })

  it('restoreAllMocks puts a spied method back and leaves the spy history alone', () => {
    const obj = { f: () => 1 }
    const spy = vi.spyOn(obj, 'f')
    spy.mockReturnValue(9)
    expect(obj.f()).toBe(9)
    vi.restoreAllMocks()
    expect(obj.f()).toBe(1)
    // Measured on vitest 4.1.12: restore is the callback alone, not mockReset.
    expect(spy).toHaveBeenCalledTimes(1)
  })

  it('the once variants answer one call each and then fall back', async () => {
    const m = vi.fn(() => 'base')
    m.mockReturnValueOnce('first')
    m.mockResolvedValueOnce('second')
    m.mockRejectedValueOnce(new Error('third'))
    expect(m()).toBe('first')
    await expect(m()).resolves.toBe('second')
    await expect(m()).rejects.toThrow('third')
    expect(m()).toBe('base')
    const p = vi.fn()
    p.mockRejectedValue(new Error('always'))
    await expect(p()).rejects.toThrow('always')
  })

  it('isMockFunction tells a mock from a plain function', () => {
    expect(vi.isMockFunction(vi.fn())).toBe(true)
    expect(vi.isMockFunction(() => 1)).toBe(false)
  })
})

describe('fake timers', () => {
  it('advanceTimersByTimeAsync lets an awaited callback settle before the next timer', async () => {
    vi.useFakeTimers()
    const seen = []
    setTimeout(async () => {
      await Promise.resolve()
      seen.push('first')
    }, 10)
    setTimeout(() => seen.push('second'), 20)
    await vi.advanceTimersByTimeAsync(30)
    vi.useRealTimers()
    expect(seen).toEqual(['first', 'second'])
  })

  it('setSystemTime moves Date.now with or without fake timers', () => {
    const fake = Date.parse('2020-01-02T03:04:05Z')
    // Measured on vitest 4.1.12: with real timers it fakes Date on its own.
    vi.setSystemTime(new Date(fake))
    expect(Date.now()).toBe(fake)
    vi.useRealTimers()
    expect(Date.now()).toBeGreaterThan(fake)
    vi.useFakeTimers()
    vi.setSystemTime(new Date(fake))
    expect(Date.now()).toBe(fake)
    vi.useRealTimers()
  })
})
