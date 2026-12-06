// Writes a global on purpose. The isolation check runs this next to leak.ts:
// if the two ever share an isolate, the second file sees this value.
;(globalThis as unknown as Record<string, unknown>).aetoxLeak = 'from-set.ts'
console.log('set')
