// What `aetox-rt test` promises a project written for vitest.
//
//   node verify/vitest-api.mjs <aetox-rt> [folder with jsdom in its node_modules]
//
// Every file of fixtures/vitest-api passes under vitest 4.1.12, so each has to pass
// here. The rest needs folders git does not keep: packages, and a neighbour of the
// project. Without jsdom the files that need a page are named and left out.
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const [exe, pages] = process.argv.slice(2).map((p) => path.resolve(p))
if (!exe) {
  console.error('usage: node verify/vitest-api.mjs <aetox-rt> [folder]')
  process.exit(2)
}
const root = path.resolve(import.meta.dirname, '..')
const jsdom = pages && path.join(pages, 'node_modules', 'jsdom')
const env = { ...process.env, ...(jsdom && fs.existsSync(jsdom) ? { AETOX_DOM_MODULE: jsdom } : {}) }
let bad = 0
const say = (ok, name, why) => {
  if (!ok) bad++
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + why}`)
}
const run = (cwd, ...args) => {
  const r = spawnSync(exe, ['test', ...args], { cwd, env, encoding: 'utf8', timeout: 300_000 })
  const lines = r.stdout.split('\n').filter((l) => l.startsWith('{')).map((l) => JSON.parse(l))
  return { files: lines.filter((l) => l.ev === 'test'), err: r.stderr }
}

const api = path.join(root, 'fixtures', 'vitest-api')
const all = fs.readdirSync(api).filter((f) => f.endsWith('.test.ts'))
const page = all.filter((f) => /@vitest-environment (jsdom|happy-dom)/.test(fs.readFileSync(path.join(api, f), 'utf8')))
const skip = env.AETOX_DOM_MODULE ? [] : page
for (const f of skip) console.log(`SKIP ${f}: no jsdom`)
const got = run(api, ...all.filter((f) => !skip.includes(f)))
for (const f of got.files) say(f.ok, f.file, f.message)
say(got.files.length === all.length - skip.length, 'every file answered', `${got.files.length} of ${all.length - skip.length} ${got.err}`)

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'vitest-api-'))
try {
  const put = (p, text) => {
    const f = path.join(tmp, p)
    fs.mkdirSync(path.dirname(f), { recursive: true })
    fs.writeFileSync(f, text)
  }
  const pkg = (where, name) => {
    put(`${where}/node_modules/${name}/package.json`, JSON.stringify({ name, version: '1.0.0', type: 'module', exports: './index.js' }))
    put(`${where}/node_modules/${name}/index.js`, `export const from = '${where}'\n`)
  }
  for (const where of ['app', 'shared']) for (const name of ['svelte', 'asked', 'left']) pkg(where, name)
  put('app/package.json', '{"type":"module"}')
  put('app/vite.config.js', "import path from 'path'\nexport default { resolve: { dedupe: ['asked'], alias: { '@near': path.resolve(import.meta.dirname, 'near.js') } } }\n")
  put('app/near.js', "export const near = 'here'\n")
  put('shared/lib.js', "export { from as svelte } from 'svelte'\nexport { from as asked } from 'asked'\nexport { from as left } from 'left'\n")
  put('app/one.test.js', `import { expect, it } from 'vitest'
import { asked, left, svelte } from '../shared/lib.js'
import { near } from '@near'
import path from 'path'
it('one copy', () => expect([svelte, asked, left]).toEqual(['app', 'app', 'shared']))
it('an alias made with node\\'s path', () => expect([near, path.basename('a/b')]).toEqual(['here', 'b']))
`)
  put('app/out.test.js', `import { expect, it } from 'vitest'
import { existsSync, readFileSync } from 'node:fs'
it('looks', () => expect(existsSync('../shared/lib.js')).toBe(true))
it('reads', () => expect(readFileSync('../shared/lib.js', 'utf8')).toContain('svelte'))
`)
  put('app/left.test.js', `import { it } from 'vitest'
it('leaves a rejection', () => { Promise.reject(new Error('left behind')) })
`)
  const app = path.join(tmp, 'app')
  const one = (f, ...flags) => run(app, ...flags, f).files[0] ?? { ok: false, message: 'no answer' }
  let r = one('one.test.js')
  say(r.ok, 'a package the project has one copy of', r.message)
  r = one('out.test.js')
  say(!r.ok && r.message.includes('--allow-fs=') && r.message.includes('lib.js'), 'a refused path is named', JSON.stringify(r))
  r = one('out.test.js', '--allow-fs=../shared')
  say(r.ok, 'test --allow-fs', r.message)
  r = one('left.test.js')
  say(!r.ok && r.message.includes('left behind'), 'a rejection nobody handles fails the file', JSON.stringify(r))
} finally {
  fs.rmSync(tmp, { recursive: true, force: true })
}
console.log(bad ? `${bad} failed` : 'all passed')
process.exit(bad ? 1 : 0)
