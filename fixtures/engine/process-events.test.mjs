// process is an emitter, and says when the program ends.
import assert from "node:assert"
import { EventEmitter } from "node:events"

const what = process.argv[2]
const say = (s) => console.log(s)
if (what === "natural") {
  let n = 0
  process.on("beforeExit", (c) => { say("before " + c); if (n++ < 2) setTimeout(() => say("more " + n), 5) })
  process.on("exit", (c) => { say("exit " + c); setTimeout(() => say("never"), 0) })
  process.exitCode = 3
} else if (what === "called") {
  process.on("beforeExit", () => say("not this"))
  process.on("exit", (c) => { say("exit " + c); process.exitCode = 9 })
  setTimeout(() => say("never"), 50)
  process.exit(4)
} else if (what === "again") {
  process.once("exit", () => { say("once"); process.exit(6) })
  setTimeout(() => {}, 5)
} else {
  const got = []
  const f = () => got.push("f"), g = () => got.push("g")
  assert.equal(process.on("x", f), process)
  assert.equal(process.prependListener("x", g), process)
  assert.equal(process.emit("x"), true)
  assert.deepEqual(got, ["g", "f"])
  assert.equal(process.listenerCount("x"), 2)
  process.removeListener("x", f).off("x", g)
  assert.equal(process.emit("x"), false)
  process.once("y", f)
  assert.deepEqual([process.emit("y"), process.emit("y")], [true, false])
  process.on("z", f); process.removeAllListeners("z")
  assert.equal(process.listeners("z").length, 0)
  assert.equal(process.setMaxListeners(20).getMaxListeners(), 20)
  const e = new EventEmitter(); let heard = 0
  assert.equal(e.emit("nobody"), false)
  e.on(EventEmitter.errorMonitor, () => heard++)
  assert.throws(() => e.emit("error", new Error("mine")), /mine/)
  assert.equal(heard, 1)
  e.on("error", () => {})
  assert.equal(e.emit("error", new Error("mine")), true)
  assert.equal(heard, 2)
  console.log("process events ok")
}
