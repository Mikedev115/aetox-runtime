// The first half of the realm-reuse leak test: this file leaves a global, a
// module-level counter and a fake clock behind on purpose. realm-leak-b.test.ts
// runs next in the same host (--workers=1) and must see none of them.
import { describe, expect, it, vi } from 'vitest'
import { bump, evaluated } from './realm-shared'

describe('realm reuse, first file', () => {
  it('writes a global', () => {
    ;(globalThis as any).realmLeakGlobal = 'from-a'
    expect((globalThis as any).realmLeakGlobal).toBe('from-a')
  })

  it('counts its own module evaluation', () => {
    expect(bump()).toBe(1)
    expect(evaluated()).toBe(1)
  })

  it('moves the clock', () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date(2001, 0, 1, 0, 0, 0))
    expect(Date.now()).toBe(new Date(2001, 0, 1, 0, 0, 0).getTime())
  })
})
