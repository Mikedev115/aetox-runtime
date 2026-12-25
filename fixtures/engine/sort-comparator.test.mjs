// One program, one seed, one answer. V8 158's Maglev inlines
// Array.prototype.sort with another algorithm than the builtin has. A comparator
// that keeps its word gives the same order in both. One that does not, and
// `list.sort(() => rnd() - 0.5)` is how people shuffle, gives another order once
// the function around it is hot: seeded data then changes in the middle of a run.
// Found on 25 Dec 2026 in a project whose test asks for exactly that.
// `v8_configure` (main.rs) switches the reducers off that do it.
//
// Engine-specific on purpose: `by` is the builtin's order for short arrays, so
// this file fails in a runtime whose builtin sorts another way.
const text = `(list, rnd, prefer) => {
  const a = list.map((o) => ({ o, free: o.n % 5 !== 0 })).filter((x) => x.free)
  if (!a.length) return null
  if (rnd) a.sort(() => rnd() - 0.5)
  a.sort((x, y) => (x.o.id === prefer ? -1 : y.o.id === prefer ? 1 : 0))
  const b = list.map((o) => ({ o, free: o.n % 3 !== 0 })).filter((x) => x.free)
  if (rnd) b.sort(() => rnd() - 0.5)
  b.sort((x, y) => Number(prefer && y.o.kind === "a") - Number(prefer && x.o.kind === "a"))
  if (!b.length) return null
  return a[0].o.id + b[0].o.id
}`
const pick = (0, eval)(text)

function by(a, c) {
  // V8's own order for short arrays: a binary insertion sort.
  const r = a.slice()
  for (let i = 1; i < r.length; i++) {
    const p = r[i]
    let l = 0, h = i
    while (l < h) { const m = l + ((h - l) >> 1); if (c(p, r[m]) < 0) h = m; else l = m + 1 }
    for (let k = i; k > l; k--) r[k] = r[k - 1]
    r[l] = p
  }
  return r
}

let seed = 20261225
const next = () => {
  seed = (seed + 0x6d2b79f5) | 0
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296
}

let wrong = 0, first = ""
for (let i = 0; i < 60000; i++) {
  const n = 1 + Math.floor(next() * 7)
  const list = Array.from({ length: n }, (_, k) => ({ id: "i" + k, n: Math.floor(next() * 30), kind: next() < 0.5 ? "a" : "b" }))
  const took = []
  const rnd = i % 9 === 0 ? undefined : () => { const v = next(); took.push(v); return v }
  const got = pick(list, rnd, i % 4 === 0 ? "i1" : undefined)
  if (!rnd) continue
  let used = 0
  const replay = () => took[used++] ?? 0.5
  const prefer = i % 4 === 0 ? "i1" : undefined
  let a = list.filter((o) => o.n % 5 !== 0)
  let want = null
  if (a.length) {
    a = by(by(a, () => replay() - 0.5), (x, y) => (x.id === prefer ? -1 : y.id === prefer ? 1 : 0))
    let b = list.filter((o) => o.n % 3 !== 0)
    b = by(by(b, () => replay() - 0.5), (x, y) => Number(prefer && y.kind === "a") - Number(prefer && x.kind === "a"))
    want = b.length ? a[0].id + b[0].id : null
  }
  if (got !== want || used !== took.length) {
    if (!wrong++) first = `call ${i}: got ${got}, want ${want}, asked ${took.length} times, want ${used}`
  }
}
if (wrong) throw new Error(`${wrong} of 60000 sorted otherwise; ${first}`)
console.log("the same order 60000 times")
