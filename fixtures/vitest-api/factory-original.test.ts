// A factory may ask for the module it is replacing: vitest hands it
// importOriginal, which answers the real module, and awaits what the factory
// returns (vitest/dist/chunks/test.DNmyFkvJ.js:4274-4286). The factory here is
// async and TypeScript on purpose — the two shapes a plain `(factory)()` could
// not carry.
import { describe, expect, it, vi } from 'vitest'
import { alpha, beta, boots } from './automock-shape'

vi.mock('./automock-shape', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./automock-shape')>()),
  alpha: vi.fn(),
}))

describe('a factory that asks for the original module', () => {
  it('runs the real module and spreads what it exports', () => {
    // The real module ran: this is its own count, not a mock.
    expect(boots).toBe(1)
    // Spread through from importOriginal, so a plain function, not a spy.
    expect(vi.isMockFunction(beta)).toBe(false)
    expect(beta()).toBe(2)
  })

  it('lets the factory replace what it names', () => {
    expect(vi.isMockFunction(alpha)).toBe(true)
    vi.mocked(alpha).mockReturnValue('replaced')
    expect(alpha('x')).toBe('replaced')
    // mockReturnValue is an implementation, and getMockImplementation answers it.
    expect(typeof vi.mocked(alpha).getMockImplementation()).toBe('function')
    expect(vi.mocked(alpha).mock.calls).toEqual([['x']])
  })
})
