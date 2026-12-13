// The second half of the leak test: same host, next file. Nothing the previous
// file did may be visible here.
import { describe, expect, it } from 'vitest'
import { bump, evaluated } from './realm-shared'

describe('realm reuse, second file', () => {
  it('is evaluated in its own copy of the module', () => {
    expect(bump()).toBe(1)
    expect(evaluated()).toBe(1)
  })

  it('does not see a global from the previous file', () => {
    expect(Object.prototype.hasOwnProperty.call(globalThis, 'realmLeakGlobal')).toBe(false)
  })

  it('runs on the real clock', () => {
    expect(Date.now()).toBeGreaterThan(new Date(2020, 0, 1).getTime())
  })
})
