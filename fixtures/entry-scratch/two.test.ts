import { describe, expect, it } from 'vitest'
import { sharedLabel } from './shared'

const MARK = 'ENTRY-TWO'

describe(MARK, () => {
  it('carries its own marker', () => {
    expect(sharedLabel(MARK)).toBe('SHARED-MODULE:ENTRY-TWO')
  })
})
