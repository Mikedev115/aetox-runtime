// Runs one test file under the runtime's vitest API and prints the result as
// one JSON object. The test file is imported like any module; the driver only
// asks the shim what it collected and what happened when it ran it.
import { } from 'vitest'
import { createRequire } from 'node:module'

const args = process.argv.slice(2)
const file = args[args.length - 1]
const given = (name) => (args.find((a) => a.startsWith(name)) ?? name).slice(name.length)
const config = JSON.parse(given('--config=') || '{}')
Object.assign(process.env, config.env)

// The require of the packages in the bundle, from the project (bundle/entry.rs).
globalThis.__aetoxRequire = createRequire(process.cwd().replace(/[\\/]*$/, '/') + 'package.json')

// Taken before a test can fake it.
const later = globalThis.setTimeout

// say is the one line this job answers with. What the file asked for and was
// not allowed to read goes along: a look at such a path answers "not there", so
// neither the test nor its reader could tell a refusal from a missing file.
function say(o) {
  const all = globalThis.__aetox && globalThis.__aetox.refused ? globalThis.__aetox.refused() : ''
  if (all) o.refused = all.split('\n')
  console.log(JSON.stringify(o))
}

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

// A file that needs a page gets one on the global object, before the module
// graph is imported: a component's module scope reads `document` while it is
// being evaluated, so a DOM installed after the import is a DOM too late.
// `--dom=` carries the library's specifier; no flag means the file runs with
// nothing installed, which is what a `@vitest-environment node` file expects.
let dom = null
const domArg = args.find((a) => a.startsWith('--dom='))
if (domArg !== undefined) {
  try {
    const installer = await import('./dom.mjs')
    dom = await installer.install(domArg.slice('--dom='.length))
  } catch (e) {
    // A DOM that could not be installed is this file failing to load, not a
    // test that failed: there is no run to report on.
    say({ loadError: 'dom: ' + String((e && e.message) || e) })
    process.exit(0)
  }
}

// A file that cannot be loaded is a failure of the run, not an empty suite:
// printing a 0/0 result here would make a broken import look like a pass.
try {
  await import(file)
} catch (e) {
  say({ loadError: String((e && e.message) || e) })
  process.exit(0)
}

const runner = globalThis.__aetoxVitest
if (!runner) {
  say({ loadError: 'the vitest shim did not load' })
} else {
  let out
  try {
    out = await runner.run({ file: given('--test='), config })
  } catch (e) {
    // A hook that throws outside a test — beforeAll, afterAll — escapes the
    // shim's own catch. It is still this file failing, and it still says why.
    say({ loadError: String((e && e.message) || e) })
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
  // Which DOM this file ran against and what installing it cost, so a run can
  // report the library and its price instead of only the tests' verdicts.
  if (dom) {
    out.dom = { library: dom.library, ms: dom.ms, globals: dom.globals }
  }
  say(out)
  // The answer is given, so whatever the file left running ends here, as it does
  // when vitest ends a file: an interval nobody cleared, a page's observers and
  // frames. Waiting for them is the job's wall time, and an error out of one
  // would fail a file whose every test has passed.
  if (dom) await dom.close()
  else {
    // A rejection nobody handled is still the file's failure. One turn first, in
    // which a handler may come.
    await new Promise((r) => later(r, 0))
    const why = globalThis.__aetox.rejected()
    if (why) say({ loadError: 'UnhandledPromiseRejection: ' + why })
  }
  process.exit(0)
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
// is the one shape the runtime's stacks use. A message stands in the stack too and
// can be very long, so it is not searched: a frame says `at`, and its place comes last.
function frameAt(raw) {
  const s = String(raw).trim()
  if (!s.startsWith('at ')) return null
  const from = Math.max(s.lastIndexOf('('), s.lastIndexOf(' ')) + 1
  const m = /^((?:[A-Za-z]:)?[^()\s]+?):(\d+):(\d+)\)?$/.exec(s.slice(from))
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
