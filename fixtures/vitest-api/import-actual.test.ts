// vi.importActual inside a factory asks for the module the double replaces,
// from the test that wrote the call — a relative specifier resolves against the
// test file, not against the shim that answers the call.
import { describe, expect, it, vi } from 'vitest'
import { twice } from './import-actual-target'

const seen = vi.hoisted(() => ({ fromFactory: 0 }))

vi.mock('./import-actual-target', async () => {
  const actual = await vi.importActual<typeof import('./import-actual-target')>('./import-actual-target')
  seen.fromFactory = actual.twice(2)
  return { ...actual, twice: vi.fn(() => 99) }
})

describe('vi.importActual in a factory', () => {
  it('loads the real module from a relative specifier', () => {
    expect(seen.fromFactory).toBe(4)
    expect(twice(3)).toBe(99)
  })
})
