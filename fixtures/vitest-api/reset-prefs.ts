// The state a test wants back: built once, while this file is evaluated, out of
// whatever the store held at that moment — the shape avatarSettings.test.ts
// depends on, where a module reads localStorage at import time and a reset is
// the only way the next read sees what the test just wrote.
//
// `born` is a fresh object on purpose: two evaluations cannot share one, which
// is what the suite tells apart from the same namespace answered twice.
export const born = {}

export const customer = String((globalThis as any).__resetStore ?? 'white')

// How many times this file's top level has run in the process.
export const boots = ((globalThis as any).__resetBoots =
  ((globalThis as any).__resetBoots ?? 0) + 1)
