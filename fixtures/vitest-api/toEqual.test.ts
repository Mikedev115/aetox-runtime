// toEqual's two rules a row with optional fields turns on: an undefined
// property is not part of the shape, and an array compares by position, so an
// element may be a matcher.
import { describe, expect, it } from 'vitest'

describe('toEqual', () => {
  it('ignores properties whose value is undefined, on either side', () => {
    expect({ kind: 'decks', name: 'สไลด์' }).toEqual({
      kind: 'decks',
      name: 'สไลด์',
      url: undefined,
      path: undefined,
      mine: undefined,
    })
    expect({ kind: 'decks', name: 'สไลด์', url: undefined }).toEqual({ kind: 'decks', name: 'สไลด์' })
    // A defined value on one side is still a difference.
    expect({ a: 1 }).not.toEqual({ a: 1, b: undefined, c: 2 })
  })

  it('compares an array slot against a matcher', () => {
    expect([{ kind: 'decks', name: 'สไลด์' }]).toEqual([
      expect.objectContaining({ kind: 'decks' }),
    ])
    expect([]).not.toEqual([expect.objectContaining({ kind: 'decks' })])
  })
})
