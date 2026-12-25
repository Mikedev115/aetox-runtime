import { afterEach, expect, it, vi } from 'vitest'
import { dev, mode, node, own } from './stub-env-target'

afterEach(() => { vi.unstubAllEnvs() })

it('changes what another module reads, and puts it back', () => {
  expect([dev(), mode(), import.meta.env.PROD]).toEqual([true, 'test', false])
  vi.stubEnv('DEV', false).stubEnv('MODE', 'production').stubEnv('VITE_THING', 'on')
  expect([dev(), mode()]).toEqual([false, 'production'])
  expect(own()).toEqual(['on', 'on'])
  vi.unstubAllEnvs()
  expect([dev(), mode()]).toEqual([true, 'test'])
  expect(own()).toEqual([undefined, undefined])
})
it('changes NODE_ENV too', () => {
  expect(node()).toBe('test')
  vi.stubEnv('NODE_ENV', 'production')
  expect(node()).toBe('production')
})
