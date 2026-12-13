// vi.useFakeTimers: one clock, and everything a test can see reads it.
//
// The shape this is written against is vitest 4.1.12's, read from its source:
// `useFakeTimers` installs @sinonjs/fake-timers with every name its table holds
// except `nextTick` and `queueMicrotask` (chunks/test.DNmyFkvJ.js:3292-3301,
// table at :2031-2090), the clock starts at `Date.now()` (:3293), and the three
// advance calls are `clock.tick` (:3271), `clock.tickAsync` (:3274) and
// `clock.runToLast` (:3249). Here the clock is the host's, so `Date`,
// `new Date()`, `performance.now()`, `setTimeout`, `setInterval` and
// `setImmediate` are all the same number: an interval armed for 1000 ms is due
// at +1000, +2000, +3000 of it and nowhere else.
//
// The three timers that were NOT faked before this round are the point of the
// file: setInterval, setImmediate and performance.now each had a real clock
// while the test believed it held one.
import { describe, expect, it, vi } from 'vitest'

describe('vi.useFakeTimers', () => {
  it('runs an interval once per period, three times in three seconds', () => {
    vi.useFakeTimers()
    try {
      const t0 = Date.now()
      const beats: number[] = []
      const id = setInterval(() => beats.push(Date.now()), 1000)

      vi.advanceTimersByTime(2999)
      expect(beats.length).toBe(2)
      expect(beats).toEqual([t0 + 1000, t0 + 2000])

      vi.advanceTimersByTime(1)
      expect(beats).toEqual([t0 + 1000, t0 + 2000, t0 + 3000])

      // clearInterval takes the fake handle the same registry the real one
      // lives in, so ten more seconds add nothing.
      clearInterval(id)
      vi.advanceTimersByTime(10_000)
      expect(beats.length).toBe(3)
      expect(vi.getTimerCount()).toBe(0)
    } finally {
      vi.useRealTimers()
    }
  })

  it('runs a setImmediate at zero, and not before', () => {
    vi.useFakeTimers()
    try {
      let ran = 0
      setImmediate(() => {
        ran++
      })
      // Armed, and still not run: nothing but an advance moves this clock.
      expect(ran).toBe(0)
      vi.advanceTimersByTime(0)
      expect(ran).toBe(1)
      vi.advanceTimersByTime(0)
      expect(ran).toBe(1)
    } finally {
      vi.useRealTimers()
    }
  })

  it('moves Date, new Date() and performance.now with the same clock', () => {
    vi.useFakeTimers()
    try {
      const t0 = Date.now()
      const p0 = performance.now()

      vi.advanceTimersByTime(3000)

      expect(Date.now()).toBe(t0 + 3000)
      expect(new Date().getTime()).toBe(t0 + 3000)
      expect(new Date(t0).getTime()).toBe(t0)
      expect(performance.now() - p0).toBe(3000)
    } finally {
      vi.useRealTimers()
    }
  })

  it('takes the clock a toFake subset names and leaves the rest real', () => {
    vi.useFakeTimers({ toFake: ['setTimeout'] })
    try {
      let fired = 0
      setTimeout(() => {
        fired++
      }, 1000)
      vi.advanceTimersByTime(1000)
      expect(fired).toBe(1)

      // `Date` was not named, so a day of fake time moves the timers and not
      // the wall clock.
      const before = Date.now()
      vi.advanceTimersByTime(86_400_000)
      expect(Date.now() - before).toBeLessThan(60_000)

      // Nor was `setInterval`: a real one does not run on fake time at all.
      let beats = 0
      const id = setInterval(() => {
        beats++
      }, 1000)
      vi.advanceTimersByTime(5000)
      expect(beats).toBe(0)
      clearInterval(id)
    } finally {
      vi.useRealTimers()
    }
  })

  it('runs what is pending and no further', () => {
    vi.useFakeTimers()
    try {
      const t0 = Date.now()
      const seen: number[] = []
      setTimeout(() => seen.push(1), 1000)
      setTimeout(() => seen.push(2), 5000)

      vi.runOnlyPendingTimers()

      expect(seen).toEqual([1, 2])
      expect(Date.now()).toBe(t0 + 5000)
    } finally {
      vi.useRealTimers()
    }
  })

  it('runs callbacks in one turn, so an await inside one has not resumed yet', async () => {
    vi.useFakeTimers()
    try {
      const order: string[] = []
      setTimeout(async () => {
        await Promise.resolve()
        order.push('first')
      }, 1000)
      setTimeout(() => order.push('second'), 2000)

      vi.advanceTimersByTime(2000)
      expect(order).toEqual(['second'])

      await Promise.resolve()
      expect(order).toEqual(['second', 'first'])
    } finally {
      vi.useRealTimers()
    }
  })

  it('advanceTimersByTimeAsync gives the promise callbacks a turn between two timers', async () => {
    vi.useFakeTimers()
    try {
      const order: string[] = []
      setTimeout(async () => {
        await Promise.resolve()
        order.push('first')
      }, 1000)
      setTimeout(() => order.push('second'), 2000)

      await vi.advanceTimersByTimeAsync(2000)

      expect(order).toEqual(['first', 'second'])
    } finally {
      vi.useRealTimers()
    }
  })

  it('setSystemTime moves the clock and keeps a pending timer at its distance', () => {
    vi.useFakeTimers()
    try {
      const t0 = Date.now()
      let fired = false
      setTimeout(() => {
        fired = true
      }, 1000)

      vi.setSystemTime(t0 + 60_000)
      expect(Date.now()).toBe(t0 + 60_000)
      expect(vi.getMockedSystemTime()?.getTime()).toBe(t0 + 60_000)

      vi.advanceTimersByTime(999)
      expect(fired).toBe(false)
      vi.advanceTimersByTime(1)
      expect(fired).toBe(true)
    } finally {
      vi.useRealTimers()
    }
  })

  it('setSystemTime on its own fakes Date and leaves the timers real', () => {
    const fixed = new Date('2020-05-05T00:00:00.000Z')
    vi.setSystemTime(fixed)
    try {
      expect(Date.now()).toBe(fixed.getTime())
      expect(new Date().getTime()).toBe(fixed.getTime())
      // The real clock is still the real one: it is not the date above.
      expect(vi.getRealSystemTime()).not.toBe(fixed.getTime())
    } finally {
      vi.useRealTimers()
    }
  })

  it('leaves process.nextTick and queueMicrotask real', async () => {
    vi.useFakeTimers()
    try {
      const t0 = Date.now()
      const order: string[] = []
      process.nextTick(() => order.push('nextTick'))
      queueMicrotask(() => order.push('microtask'))
      setTimeout(() => order.push('timer'), 0)

      // Both settle with the clock standing still: neither is in the fake
      // queue, which is what vitest does with them. A faked nextTick would
      // never settle this await at all.
      await new Promise<void>((resolve) => process.nextTick(resolve))
      await new Promise<void>((resolve) => queueMicrotask(resolve))
      expect(order.slice().sort()).toEqual(['microtask', 'nextTick'])
      expect(Date.now()).toBe(t0)

      vi.advanceTimersByTime(0)
      expect(order[order.length - 1]).toBe('timer')
    } finally {
      vi.useRealTimers()
    }
  })

  it('useRealTimers puts every global back, and real seconds run again', async () => {
    const before = {
      setTimeout,
      clearTimeout,
      setInterval,
      clearInterval,
      setImmediate,
      clearImmediate,
      Date,
    }

    vi.useFakeTimers()
    expect(setTimeout).not.toBe(before.setTimeout)
    expect(clearTimeout).not.toBe(before.clearTimeout)
    expect(setInterval).not.toBe(before.setInterval)
    expect(clearInterval).not.toBe(before.clearInterval)
    expect(setImmediate).not.toBe(before.setImmediate)
    expect(clearImmediate).not.toBe(before.clearImmediate)

    vi.useRealTimers()

    expect(setTimeout).toBe(before.setTimeout)
    expect(clearTimeout).toBe(before.clearTimeout)
    expect(setInterval).toBe(before.setInterval)
    expect(clearInterval).toBe(before.clearInterval)
    expect(setImmediate).toBe(before.setImmediate)
    expect(clearImmediate).toBe(before.clearImmediate)
    expect(Date).toBe(before.Date)

    const t = Date.now()
    const p = performance.now()
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(Date.now()).toBeGreaterThan(t)
    expect(performance.now() - p).toBeGreaterThan(5)
  })
})
