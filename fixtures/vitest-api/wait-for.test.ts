import { afterEach, expect, it, vi } from 'vitest'

afterEach(() => { vi.useRealTimers() })

it('answers in the same turn when the callback is content', async () => {
  let landed = false
  let p: Promise<void> = Promise.resolve()
  for (let i = 0; i < 4; i++) p = p.then(() => {})
  void p.then(() => { landed = true })
  await vi.waitFor(() => {})
  expect(landed).toBe(false)
})
it('tries again until it holds, and gives the last error', async () => {
  let n = 0
  await vi.waitFor(() => { if (++n < 3) throw new Error('not yet') }, { interval: 5 })
  expect(n).toBe(3)
  await expect(vi.waitFor(() => { throw new Error('never') }, { timeout: 30, interval: 5 })).rejects.toThrow('never')
  await expect(vi.waitUntil(() => false, { timeout: 30, interval: 5 })).rejects.toThrow('Timed out')
})
it('moves a fake clock', async () => {
  vi.useFakeTimers()
  let done = false
  setTimeout(() => { done = true }, 200)
  await vi.waitFor(() => expect(done).toBe(true))
})
