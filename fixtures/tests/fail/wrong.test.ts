import { describe, it, expect } from 'vitest'

// One test that must fail, so the runner's report of a failure is what the
// gate checks — a runner that reports everything as passing is not a runner.
describe('deliberately wrong', () => {
  it('expects the wrong number', () => {
    expect(2 + 2).toBe(5)
  })
})
