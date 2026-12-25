// An interval nobody clears, and one that throws, do not outlive the file: this
// one is done as soon as its test is.
import { expect, it } from 'vitest'

it('passes', () => {
  setInterval(() => {}, 1000)
  setTimeout(() => { throw new Error('after the file') }, 200)
  expect(1).toBe(1)
})
