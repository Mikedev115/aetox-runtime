try {
  await import('/test.mjs')
} catch (e) {
  // The stack, not only the message: a bundle that loads but throws on its
  // first binding call names the file and line in the stack and nowhere else.
  window.__aetoxResolve({ loadError: String((e && (e.stack || e.message)) || e) })
  throw e
}
const runner = globalThis.__aetoxVitest
if (!runner) {
  window.__aetoxResolve({ loadError: 'the vitest shim did not load' })
} else {
  window.__aetoxResolve(await runner.run())
}
