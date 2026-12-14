function call(op, args) {
  const xhr = new XMLHttpRequest()
  xhr.open('POST', '/__fs', false)
  xhr.setRequestHeader('content-type', 'application/json')
  xhr.send(JSON.stringify({ op: op, args: args }))
  let res
  try { res = JSON.parse(xhr.responseText || '{}') } catch (e) { throw new Error('aetox fs bridge: ' + xhr.status) }
  if (res.error) throw new Error(res.error)
  return res.value
}
function bytes(v) { return Uint8Array.from(v) }
export function readFileSync(p, enc) {
  const v = call('readFileSync', [String(p), typeof enc === 'string' ? enc : null])
  return typeof enc === 'string' ? v : bytes(v)
}
export function existsSync(p) { return call('existsSync', [String(p)]) }
// readdirSync answers bare names unless the caller asked for withFileTypes,
// as vitest does: entry.isDirectory is not a function came from this
// returning strings where node returns a Dirent.
export function readdirSync(p, opts) {
  const types = !!(opts && opts.withFileTypes)
  const v = call('readdirSync', [String(p), types])
  if (!types) return v
  return v.map((e) => ({ name: e.name, isDirectory: () => e.dir, isFile: () => !e.dir }))
}
export function writeFileSync(p, data) { return call('writeFileSync', [String(p), String(data)]) }
export function mkdirSync(p) { return call('mkdirSync', [String(p)]) }
export function rmSync(p) { return call('rmSync', [String(p)]) }
export function statSync(p) {
  const s = call('statSync', [String(p)])
  return { size: s.size, mtimeMs: s.mtimeMs, isDirectory: () => s.dir, isFile: () => !s.dir }
}
const fs = { readFileSync, existsSync, readdirSync, writeFileSync, mkdirSync, rmSync, statSync }
export default fs
