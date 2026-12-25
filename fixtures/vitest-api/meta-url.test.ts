// import.meta.url is the test file's own URL, as vitest gives every module.
// A bundle's own URL is the suite's temp file, so a test that reads a source
// file beside itself looked in the wrong directory (deskFocus).
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

describe('import.meta.url', () => {
  it('points at this file', () => {
    expect(import.meta.url.endsWith('/meta-url.test.ts')).toBe(true)
    expect(import.meta.url.startsWith('file:///')).toBe(true)
  })

  it('reads a file beside the test through it', () => {
    const text = readFileSync(new URL('./meta-url.test.ts', import.meta.url), 'utf8')
    expect(text).toContain('points at this file')
  })
})

it('import.meta.dirname and filename are the test file\'s own', () => {
  expect(import.meta.filename.replaceAll('\\', '/')).toMatch(/\/fixtures\/vitest-api\/meta-url\.test\.ts$/)
  expect(import.meta.dirname.replaceAll('\\', '/')).toMatch(/\/fixtures\/vitest-api$/)
})
