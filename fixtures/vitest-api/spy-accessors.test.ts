// A spy replaces a property of whatever shape it has: a measurement is a
// getter (offsetHeight, innerWidth), and a module namespace's export is a
// getter with no setter. Reading either to get "the original" is the bug this
// pins: a getter run on the wrong receiver throws, and a number installed as a
// function is not a number any more.
import { describe, expect, it, vi } from 'vitest'
import * as target from './spy-accessors-target'

describe('spyOn a property that is not a plain method', () => {
  it('spies on an accessor without running it on the wrong receiver', () => {
    const box = {
      width: 10,
      get doubled() {
        if (this === box) return this.width * 2
        throw new TypeError('getter ran on the wrong receiver')
      },
    }
    const spy = vi.spyOn(box, 'doubled', 'get').mockReturnValue(99)
    expect(box.doubled).toBe(99)
    expect(spy).toHaveBeenCalledTimes(1)
    spy.mockRestore()
    expect(box.doubled).toBe(20)
  })

  it('spies on a module namespace export', () => {
    // A computed key is the read a bundler cannot fold to the function: that is
    // the read a component makes when it passes `store.openX` around.
    const key = 'twice'
    const ns = target as unknown as Record<string, (n: number) => number>
    expect(ns[key](3)).toBe(6)
    const spy = vi.spyOn(target, 'twice').mockReturnValue(42)
    expect(ns[key](3)).toBe(42)
    expect(spy).toHaveBeenCalledWith(3)
    spy.mockRestore()
    expect(ns[key](3)).toBe(6)
  })
})
