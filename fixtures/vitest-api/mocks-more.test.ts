import { afterEach, expect, it, vi } from 'vitest'
import { base, Thing } from './mocks-more/base'
import { Thing as Other } from './mocks-more/other'
import { nine, seen, six } from './mocks-more/user'

vi.mock('./mocks-more/loud', () => ({ loud: 'quiet' }))
// Its factory runs when user.ts asks, and base.ts was imported before that.
vi.mock('./mocks-more/data', () => ({ data: { ...base(5) } }))

afterEach(() => vi.restoreAllMocks())

it('a factory that takes no parameter keeps the real module out', () => {
  expect(seen.loud).toBe('quiet')
})

it('a factory may use what an earlier import brought', () => {
  expect(seen.data).toEqual({ n: 5 })
})

it('two classes of one name keep it', () => {
  expect([Thing.name, Other.name, new Other().constructor.name]).toEqual(['Thing', 'Thing', 'Thing'])
})

it('a spy on an awaited module is seen by who imports it', async () => {
  const mod = await import('./mocks-more/other')
  vi.spyOn(mod, 'twice').mockReturnValue(1)
  vi.spyOn(mod, 'thrice').mockReturnValue(2)
  expect([six(), nine()]).toEqual([1, 2])
  vi.restoreAllMocks()
  expect([six(), nine()]).toEqual([6, 9])
})

it('doMock holds for the imports that come after it', async () => {
  vi.doMock('./mocks-more/base', () => ({ base: () => 'late' }))
  vi.resetModules()
  expect((await import('./mocks-more/base')).base(1)).toBe('late')
  vi.doUnmock('./mocks-more/base')
  vi.resetModules()
  expect((await import('./mocks-more/base')).base(1)).toEqual({ n: 1 })
})

it('a function that is written out as text is only its own text', () => {
  const f = () => { const inner = () => 1; return inner() }
  expect(new Function('return (' + f.toString() + ')()')()).toBe(1)
})
