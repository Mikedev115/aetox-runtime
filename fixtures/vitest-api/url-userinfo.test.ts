// The URL the runtime hands a page keeps the credentials apart from the host,
// as the WHATWG URL does: a page that refuses an address with a username asks
// `url.username` (browserHistory, browserFavicon). Nothing reads them as part
// of the host, and the origin never carries them.
import { describe, expect, it } from 'vitest'

describe('URL userinfo', () => {
  it('keeps the credentials out of host and origin, and in href', () => {
    const u = new URL('https://user:secret@example.com/logo.svg')
    expect(u.username).toBe('user')
    expect(u.password).toBe('secret')
    expect(u.host).toBe('example.com')
    expect(u.hostname).toBe('example.com')
    expect(u.origin).toBe('https://example.com')
    expect(u.href).toBe('https://user:secret@example.com/logo.svg')
  })

  it('writes an empty password without its colon, as Node does', () => {
    expect(new URL('https://user:@example.com/').href).toBe('https://user@example.com/')
    expect(new URL('https://:pass@example.com/').href).toBe('https://:pass@example.com/')
    expect(new URL('https://user@example.com/x').username).toBe('user')
  })

  it('resolves a relative address against the credentials too', () => {
    expect(new URL('/next', 'https://user:secret@example.com/a/b').href).toBe(
      'https://user:secret@example.com/next',
    )
  })

  it('moves host and href when hostname is written, every-interface too', () => {
    const u = new URL('http://[::]:8000/')
    expect(u.hostname).toBe('[::]')
    expect(u.port).toBe('8000')
    u.hostname = 'localhost'
    expect(u.host).toBe('localhost:8000')
    expect(u.href).toBe('http://localhost:8000/')
  })
})
