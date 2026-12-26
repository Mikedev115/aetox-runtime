// @vitest-environment jsdom
import { expect, it, vi } from 'vitest'

it('a listener of the page ends with a signal of the host', () => {
  const stop = new AbortController()
  const heard = vi.fn()
  window.addEventListener('ping', heard, { signal: stop.signal })
  document.body.addEventListener('ping', heard, { signal: stop.signal })
  window.dispatchEvent(new Event('ping'))
  document.body.dispatchEvent(new Event('ping'))
  expect(heard).toHaveBeenCalledTimes(2)
  stop.abort()
  window.dispatchEvent(new Event('ping'))
  document.body.dispatchEvent(new Event('ping'))
  window.addEventListener('ping', heard, { signal: stop.signal })
  window.dispatchEvent(new Event('ping'))
  expect(heard).toHaveBeenCalledTimes(2)
})
