// The module automock.test.ts mocks. Nothing in the fixture may run this file:
// `vi.mock('./automock-shape')` is answered by spies built from its export
// names, and a counter here would prove the real module had been executed.
export let boots = 0
boots++

export const alpha = (x: string) => `alpha:${x}`
export function beta() {
  return 2
}
export async function gamma() {
  return 'g'
}
export const shape = { count: 1, bump() { return this.count + 1 } }
export default function main() {
  return 'main'
}
