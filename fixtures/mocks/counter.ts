// A module a test replaces with vi.mock: the real one returns 1, and the test
// that mocks it expects the factory's answer instead.
export function step(): number {
  return 1
}

export function label(): string {
  return 'real'
}
