import { describe, expect, it } from 'vitest'
import { sharedLabel } from '../shared'

const MARK = 'DUP-A'

describe(MARK, () => {
  it('carries the marker of the file in a/', () => {
    expect(sharedLabel(MARK)).toBe('SHARED-MODULE:DUP-A')
  })
})
