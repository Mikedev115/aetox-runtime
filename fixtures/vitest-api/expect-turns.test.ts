import { expect, it } from 'vitest'

// How many turns of the promise queue an awaited matcher takes. Code under test that
// has started and not finished gets that far in the meantime, and tests lean on it.
async function turns(f: () => Promise<unknown>) {
  let n = 0
  let on = true
  const tick = () => {
    if (!on) return
    n++
    Promise.resolve().then(tick)
  }
  tick()
  await f()
  on = false
  return n
}

it('takes as many as vitest does', async () => {
  expect(await turns(async () => {})).toBe(2)
  expect(await turns(() => expect(Promise.reject(new Error('a'))).rejects.toThrow('a'))).toBe(8)
  expect(await turns(async () => { await expect(Promise.resolve(1)).resolves.toBe(1) })).toBe(9)
  expect(await turns(async () => { await expect(async () => { throw new Error('q') }).rejects.toThrow() })).toBe(9)
})
