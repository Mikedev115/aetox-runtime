import { describe, expect, it } from 'vitest'
import { sharedLabel } from '../shared'

const MARK = 'DUP-B'

describe(MARK, () => {
  it('carries the marker of the file in b/', () => {
    expect(sharedLabel(MARK)).toBe('SHARED-MODULE:DUP-B')
  })
})
