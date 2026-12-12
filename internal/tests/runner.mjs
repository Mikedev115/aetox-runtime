// Runs one test file under the runtime's vitest API and prints the result as
// one JSON object. The test file is imported like any module; the driver only
// asks the shim what it collected and what happened when it ran it.
import { } from 'vitest'

const args = process.argv.slice(2)
const file = args[args.length - 1]

// globals before anything else is imported: a library that registers its
// cleanup by looking for a global afterEach (testing-library among them) asks
// while it loads, so setting these after the file is imported is too late.
if (args.includes('--globals')) {
  const vitest = await import('vitest')
  const names = ['describe', 'it', 'test', 'expect', 'beforeEach', 'afterEach', 'beforeAll', 'afterAll', 'vi']
  for (const name of names) {
    if (vitest[name] !== undefined && globalThis[name] === undefined) globalThis[name] = vitest[name]
  }
}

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
  let out
  try {
    out = await runner.run()
  } catch (e) {
    // A hook that throws outside a test — beforeAll, afterAll — escapes the
    // shim's own catch. It is still this file failing, and it still says why.
    console.log(JSON.stringify({ loadError: String((e && e.message) || e) }))
    process.exit(0)
  }
  // Where a failing test threw, when the shim names it: the fields it set on
  // the failure, or the first frame of the stack it kept that names the file we
  // ran. A shim that reports only a name and a message leaves the place out —
  // the driver never guesses a line a stack did not give (contract §6).
  for (const f of out.failures || []) {
    const at = place(f, file)
    if (at) {
      f.file = at.file
      f.line = at.line
    }
  }
  console.log(JSON.stringify(out))
}

// place is one failure's file and line, or null when nothing named them.
function place(f, ran) {
  if (!f) return null
  const given = Number(f.line)
  if (typeof f.file === 'string' && f.file !== '' && given > 0) {
    return { file: f.file, line: Math.floor(given) }
  }
  const stack = typeof f.stack === 'string' ? f.stack : ''
  for (const raw of stack.split('\n')) {
    const frame = frameAt(raw)
    if (frame && sameScript(frame.file, ran)) return frame
  }
  return null
}

// frameAt reads `... at fn (path:line:col)` and `... at path:line:col`, which
// is the one shape the runtime's stacks use.
function frameAt(raw) {
  const frameRe = /\(?((?:[A-Za-z]:)?[^()\s]+?):(\d+):(\d+)\)?$/
  const m = frameRe.exec(String(raw).trim())
  if (!m) return null
  const line = Number(m[2])
  if (!(line > 0)) return null
  return { file: m[1], line }
}

// sameScript compares a frame's path with the file we ran: the same script is
// written once absolute by one caller and once relative by another, and on
// Windows the separator differs inside one stack.
function sameScript(a, b) {
  const x = norm(a)
  const y = norm(b)
  if (x === '' || y === '') return false
  return x === y || x.endsWith(y) || y.endsWith(x)
}

function norm(p) {
  let s = String(p).replace(/\\/g, '/')
  if (s.startsWith('file://')) s = s.slice(7)
  while (s.startsWith('./')) s = s.slice(2)
  return s.toLowerCase()
}
