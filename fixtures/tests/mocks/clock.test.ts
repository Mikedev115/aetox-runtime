import { describe, it, expect, vi } from 'vitest'

describe('mocks and clocks', () => {
  it('records calls on a mock', () => {
    const f = vi.fn((x: number) => x + 1)
    expect(f(1)).toBe(2)
    expect(f.mock.calls.length).toBe(1)
  })

  it('spies on a method and restores it', () => {
    const obj = { greet: (n: string) => 'hi ' + n }
    const spy = vi.spyOn(obj, 'greet')
    expect(obj.greet('aetox')).toBe('hi aetox')
    expect(spy.mock.calls[0][0]).toBe('aetox')
    spy.mockRestore()
    expect(obj.greet('back')).toBe('hi back')
  })

  it('advances a fake clock without waiting', () => {
    vi.useFakeTimers()
    let fired = 0
    setTimeout(() => {
      fired = 1
    }, 1000)
    expect(fired).toBe(0)
    vi.advanceTimersByTime(1000)
    expect(fired).toBe(1)
    vi.useRealTimers()
  })
})
