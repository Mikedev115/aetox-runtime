import { describe, it, expect, vi } from 'vitest'
import { step, label } from '../../mocks/counter'

// The import above is what makes this hard: an ES module runs every import
// before the first statement, so this call is registered too late for it unless
// the build answers the specifier with the factory instead.
vi.mock('../../mocks/counter', () => ({
  step: () => 42,
  label: () => 'mocked',
}))

describe('vi.mock', () => {
  it('answers with the factory, not the module on disk', () => {
    expect(step()).toBe(42)
    expect(label()).toBe('mocked')
  })
})
