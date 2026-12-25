import { expect, it } from 'vitest'
import data from './web-edges.json' with { type: 'json' }

it('atob refuses what is not base64, and takes what is without its padding', () => {
  for (const bad of ['%%%', 'a', 'ab=c', 'abc==', '=']) expect(() => atob(bad), bad).toThrow()
  expect(atob(' aGk= ')).toBe('hi')
  expect(atob('aGk')).toBe('hi')
  expect(atob('')).toBe('')
})
it('a request keeps its cache mode', () => {
  const r = new Request('https://a.test/', { cache: 'no-store' })
  expect([r.cache, r.clone().cache, new Request(r).cache, new Request('https://a.test/').cache]).toEqual(['no-store', 'no-store', 'no-store', 'default'])
})
it('imports json', () => { expect(data).toEqual({ a: 1 }) })
