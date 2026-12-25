// A program ends when nothing it waits for is left. A timer that was unref'd is
// not waited for, and AbortSignal.timeout is one.
import { spawnSync } from "node:child_process"
import assert from "node:assert"

if (process.argv[2] === "child") {
  setTimeout(() => console.log("late"), 20000).unref()
  setInterval(() => {}, 5000).unref()
  AbortSignal.timeout(20000)
  AbortSignal.any([new AbortController().signal, AbortSignal.timeout(20000)])
  const again = setTimeout(() => console.log("refed"), 60).unref()
  again.ref()
  setTimeout(() => console.log("unrefed, but in time"), 20).unref()
} else {
  const s = AbortSignal.timeout(30)
  await new Promise((r) => { s.addEventListener("abort", r); setTimeout(r, 2000) })
  assert.equal(s.aborted, true)
  assert.equal(s.reason.name, "TimeoutError")
  const c = new AbortController(), any = AbortSignal.any([c.signal, AbortSignal.timeout(9000)])
  assert.equal(any.aborted, false)
  c.abort(new Error("mine"))
  assert.equal(any.aborted, true)
  assert.equal(any.reason.message, "mine")
  assert.equal(AbortSignal.any([AbortSignal.abort("x"), c.signal]).reason, "x")
  assert.throws(() => AbortSignal.any([1]), TypeError)
  const h = setTimeout(() => {}, 1)
  assert.equal(h.hasRef(), true)
  assert.equal(h.unref().hasRef(), false)
  console.log("signals ok")
}
