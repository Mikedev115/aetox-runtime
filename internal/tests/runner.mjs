// Runs one test file under the runtime's vitest API and prints the result as
// one JSON object. The test file is imported like any module; the driver only
// asks the shim what it collected and what happened when it ran it.
import { } from 'vitest'

const file = process.argv[process.argv.length - 1]

// A file that cannot be loaded is a failure of the run, not an empty suite:
// printing a 0/0 result here would make a broken import look like a pass.
try {
  await import(file)
} catch (e) {
  console.log(JSON.stringify({ loadError: String((e && e.message) || e) }))
  process.exit(0)
}

const runner = globalThis.__aetoxVitest
if (!runner) {
  console.log(JSON.stringify({ loadError: 'the vitest shim did not load' }))
} else {
  const out = await runner.run()
  console.log(JSON.stringify(out))
}
