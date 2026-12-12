// The order onTestFinished and onTestFailed promise (@vitest/runner/dist/
// chunk-artifact.js:2939-2990): each hook runs when its own test ends, after
// afterEach, newest first ("stack"), and onTestFailed only when that test
// failed. Each test here reads what the previous test left behind.
import { afterEach, describe, expect, it, onTestFailed, onTestFinished } from 'vitest'

const order: string[] = []

describe('onTestFinished', () => {
  afterEach(() => {
    order.push('afterEach')
  })

  it('runs its hooks after afterEach, newest first', () => {
    onTestFinished(() => order.push('first registered'))
    onTestFinished(() => order.push('second registered'))
  })

  it('saw the previous test settle in that order', () => {
    expect(order).toEqual(['afterEach', 'second registered', 'first registered'])
  })

  it('registers a failed-only hook that a pass does not fire', () => {
    order.length = 0
    onTestFailed(() => order.push('failed hook'))
    onTestFinished(() => order.push('finished hook'))
  })

  it('saw the finished hook run and the failed hook stay quiet', () => {
    expect(order).toEqual(['afterEach', 'finished hook'])
  })
})
