import { describe, expect, it } from 'vitest'
import { sharedLabel } from './shared'

const MARK = 'ENTRY-FOUR'

describe(MARK, () => {
  it('carries its own marker', () => {
    expect(sharedLabel(MARK)).toBe('SHARED-MODULE:ENTRY-FOUR')
  })
})
