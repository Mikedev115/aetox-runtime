// A factory written in a test file closes over what vi.hoisted answers, and
// takes the real module as its first argument under whatever name it likes.
// Both are the test file's own scope under vitest; here the factory is lifted
// into a module of its own, so both have to be carried there.
import { describe, expect, it, vi } from 'vitest'
import { name, other } from './hoisted-target'

const api = vi.hoisted(() => ({ name: vi.fn(), runs: { made: 1 } }))

vi.mock('./hoisted-target', async (orig) => ({
  ...(await orig<typeof import('./hoisted-target')>()),
  name: api.name,
}))

describe('a factory that reads what vi.hoisted made', () => {
  it('sees the same spy the test writes to', () => {
    expect(vi.isMockFunction(name)).toBe(true)
    expect(name).toBe(api.name)
    vi.mocked(name).mockReturnValue('mocked')
    expect(name('x')).toBe('mocked')
    expect(api.name.mock.calls).toEqual([['x']])
  })

  it('still spread the real module through the parameter it named orig', () => {
    expect(other()).toBe('real-other')
    expect(api.runs.made).toBe(1)
  })
})
