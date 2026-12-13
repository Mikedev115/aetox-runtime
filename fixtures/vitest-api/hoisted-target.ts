// The module hoisted.test.ts replaces. Its own exports are what the factory
// spreads when it asks for the original.
export const name = (x: string) => `real:${x}`
export function other() {
  return 'real-other'
}
