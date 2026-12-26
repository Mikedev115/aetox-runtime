import { expect, it } from 'vitest'

it('a list of patterns, braces and a pattern that takes away', async () => {
  const lazy = import.meta.glob<{ default: string }>([
    './glob/{a,b}.ts', // two of them
    './glob/**/*.ts',
    '!./glob/b.ts',
  ])
  expect(Object.keys(lazy)).toEqual(['./glob/a.ts', './glob/deep/c.ts'])
  expect((await lazy['./glob/deep/c.ts']()).default).toBe('C')
})

it('eager gives the module, or the export that is asked for', async () => {
  const whole = import.meta.glob<Record<string, unknown>>('./glob/*.ts', { eager: true })
  expect(whole['./glob/b.ts'].default).toBe('B')
  const named = import.meta.glob<() => string>('./glob/*.ts', { eager: true, import: 'setup' })
  expect(Object.values(named).map((f) => f())).toEqual(['a', 'b'])
  const later = import.meta.glob<() => string>('./glob/a.ts', { import: 'setup' })
  expect((await later['./glob/a.ts']())()).toBe('a')
  expect(import.meta.glob('./glob/*.txt', { eager: true, query: '?raw', import: 'default' })).toEqual({ './glob/n.txt': expect.stringContaining('only text') })
})

it('nothing that matches is an empty object', () => {
  expect(import.meta.glob('./glob/*.none')).toEqual({})
  expect(import.meta.glob('./not-there/*.ts', { eager: true })).toEqual({})
})
