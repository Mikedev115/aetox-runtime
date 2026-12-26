// The same program under node and under aetox-rt says the same thing.
//
//   node verify/node-parity.mjs <aetox-rt> [name ...]
//
// Every file of fixtures/node-parity is run by both, and the two outputs are
// compared line by line. A file prints what a program can see; what may honestly
// differ (a time, a port, an order the network decides) it leaves out.
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'

const [exe, ...only] = process.argv.slice(2)
if (!exe) {
  console.error('usage: node verify/node-parity.mjs <aetox-rt> [name ...]')
  process.exit(2)
}
const at = path.resolve(import.meta.dirname, '..', 'fixtures', 'node-parity')
const said = (cmd, args) => {
  const r = spawnSync(cmd, args, { cwd: at, encoding: 'utf8', timeout: 120_000 })
  return { out: r.stdout.replaceAll('\r\n', '\n').trimEnd().split('\n'), end: r.status, err: r.stderr }
}
let bad = 0
for (const f of fs.readdirSync(at).filter((f) => !only.length || only.some((n) => f.startsWith(n)))) {
  const node = said(process.execPath, [f])
  const rt = said(path.resolve(exe), ['run', '-A', f])
  const lines = Math.max(node.out.length, rt.out.length)
  const off = Array.from({ length: lines }, (_, i) => i).filter((i) => node.out[i] !== rt.out[i])
  const same = !off.length && node.end === rt.end
  if (!same) bad++
  console.log(`${same ? 'PASS' : 'FAIL'} ${f}: ${lines - off.length} of ${lines} lines${node.end === rt.end ? '' : `, exit ${rt.end} and node ${node.end}`}`)
  for (const i of off.slice(0, 8)) console.log(`  node ${node.out[i]}\n  rt   ${rt.out[i]}`)
  if (!same && rt.err) console.log('  ' + rt.err.trim().split('\n').slice(0, 6).join('\n  '))
}
console.log(bad ? `${bad} failed` : 'all the same')
process.exit(bad ? 1 : 0)
