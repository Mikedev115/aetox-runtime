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

  // One pipe for stdout and stderr and a line longer than it holds: `2>&1 | tail` in a
  // shell. On Windows esbuild, had it the pipe too, would leave the writer waiting for good.
  const sh = process.platform === 'win32' ? path.join(process.env.ProgramFiles ?? '', 'Git', 'bin', 'sh.exe') : '/bin/sh'
  if (fs.existsSync(sh)) {
    const N = 300_000
    put('pipe/package.json', '{"type":"module"}')
    put('pipe/long.test.js', `import { it } from 'vitest'\nit('long', () => { throw new Error('x'.repeat(${N})) })\n`)
    const p = spawnSync(sh, ['-c', '"$1" test long.test.js 2>&1 | wc -c', 'sh', exe.replaceAll('\\', '/')], { cwd: path.join(tmp, 'pipe'), encoding: 'utf8', timeout: 60_000 })
    say(Number(p.stdout) >= N, 'a long line into a pipe', p.error ? 'it did not end' : `${p.stdout} ${p.stderr}`)
  } else console.log('SKIP a long line: no sh')

  // Every module has its own import.meta, and a package of a workspace, which is a
  // link in node_modules, has the one of its real place.
  put('place/app/package.json', '{"type":"module"}')
  put('place/app/src/deep/own.js', "export const own = [import.meta.url, import.meta.dirname, import.meta.filename, 'import.meta.url']\n")
  put('place/core/package.json', '{"name":"core","type":"module","exports":"./src/index.ts"}')
  put('place/core/src/index.ts', "import { existsSync } from 'node:fs'\nexport const url: string = import.meta.url\nexport const beside = () => existsSync(new URL('./data.txt', import.meta.url))\n")
  put('place/core/src/data.txt', 'x')
  fs.mkdirSync(path.join(tmp, 'place/app/node_modules'))
  fs.symlinkSync(path.join(tmp, 'place/core'), path.join(tmp, 'place/app/node_modules/core'), 'junction')
  put('place/app/src/place.test.js', `import { expect, it } from 'vitest'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { own } from './deep/own.js'
import { beside, url } from 'core'
const deep = path.join(import.meta.dirname, 'deep')
it('a neighbour', () => expect([fileURLToPath(own[0]), ...own.slice(1)]).toEqual([path.join(deep, 'own.js'), deep, path.join(deep, 'own.js'), 'import.meta.url']))
it('a package that is a link', () => expect([url.endsWith('/place/core/src/index.ts'), beside()]).toEqual([true, true]))
`)
  r = run(path.join(tmp, 'place/app'), '-A', 'src/place.test.js').files[0] ?? { message: 'no answer' }
  say(r.ok, 'import.meta of every module', r.message)

  // No test in a file, or in a describe, and what vitest 4.1.12 answered for each:
  // '' where it passes, else a piece of what it says.
  const NONE = 'No test suite found in file'
  const EMPTY = 'No test found in suite '
  const from = (names) => `import { ${names} } from 'vitest'\n`
  const PASS = "it('one', () => { expect(1).toBe(1) })\n"
  const cases = {
    'imports.test.ts': [from('it') + 'export const x = 1\n', NONE],
    'zero-bytes.test.ts': ['', NONE],
    'script.test.ts': ["import assert from 'node:assert'\nassert.equal(1, 1)\n", NONE],
    'node-has-it.test.ts': ["import { test } from 'node:test'\ntest('there', () => {})\n", NONE],
    'never-declared.test.ts': [from('it') + "if (false) it('no', () => {})\n", NONE],
    'each-of-none.test.ts': [from('it') + "it.each([])('%s', () => {})\n", NONE],
    'empty-describe.test.ts': [from('describe') + "describe('a', () => {})\n", EMPTY + 'a'],
    'empty-inside.test.ts': [from('describe, expect, it') + "describe('a', () => { " + PASS + "describe('b', () => {}) })\n", 'a > b: ' + EMPTY + 'b'],
    'empty-beside.test.ts': [from('describe, expect, it') + PASS + "describe('a', () => {})\n", EMPTY + 'a'],
    'skipped.test.ts': [from('it') + "it.skip('later', () => {})\n", ''],
    'todo.test.ts': [from('it') + "it.todo('later')\n", ''],
    'describe-skipped.test.ts': [from('describe') + "describe.skip('a', () => {})\n", ''],
    'describe-todo.test.ts': [from('describe') + "describe('a')\n", ''],
    'all-skipped-inside.test.ts': [from('describe') + "describe('a', () => { describe.skip('b', () => {}) })\n", ''],
    'only-beside.test.ts': [from('describe, expect, it') + "it.only('one', () => { expect(1).toBe(1) })\ndescribe('a', () => {})\n", ''],
    'awaits.test.ts': [from('describe, expect, it') + "describe('a', async () => { await null; " + PASS + '})\n', ''],
  }
  const answers = (dir, table) => {
    for (const [f, [text]] of Object.entries(table)) put(`${dir}/${f}`, text)
    const got = run(path.join(tmp, dir), ...Object.keys(table)).files
    for (const [f, [, want]] of Object.entries(table)) {
      const g = got.find((x) => x.file === f) ?? { ok: false, message: 'no answer' }
      say(want === '' ? g.ok : !g.ok && String(g.message).includes(want), `${dir}/${f}`, JSON.stringify(g))
    }
  }
  put('testless/package.json', '{"type":"module","devDependencies":{"vitest":"4.1.12"}}')
  answers('testless', cases)

  // With globals nothing is imported, and a helper may bring what is.
  put('globals/package.json', '{"type":"module"}')
  put('globals/vitest.config.ts', "export default { test: { globals: true, exclude: ['scripts/**'] } }\n")
  put('globals/helper.ts', from('expect, it') + "export const check = (n) => it('n is ' + n, () => { expect(n).toBe(1) })\n")
  answers('globals', {
    'passes.test.ts': [PASS, ''],
    'fails.test.ts': ["it('one', () => { expect(1).toBe(2) })\n", 'expected 1 to be 2'],
    'by-helper.test.ts': ["import { check } from './helper'\ncheck(1)\n", ''],
    'by-helper-fails.test.ts': ["import { check } from './helper'\ncheck(2)\n", 'expected 2 to be 1'],
    'nothing.test.ts': ['', NONE],
    // Not vitest's to run: a module here, as ever.
    'helper.ts': [from('expect, it') + "export const check = (n) => it('n is ' + n, () => { expect(n).toBe(1) })\n", ''],
    'scripts/build.test.mjs': ["import { test } from 'node:test'\ntest('node has it', () => {})\n", ''],
  })

  put('lenient/vitest.config.ts', 'export default { test: { passWithNoTests: true } }\n')
  answers('lenient', { 'zero-bytes.test.ts': ['', ''], 'empty-describe.test.ts': [cases['empty-describe.test.ts'][0], ''] })

  // No vitest in sight: a script that does not throw passes.
  answers('plain', { 'zero-bytes.test.mjs': ['', ''], 'script.test.mjs': [cases['script.test.ts'][0], ''], 'imports.test.mjs': [cases['imports.test.ts'][0], NONE] })

  // A folder is what vitest takes of it, whoever names it: a project's other
  // scripts write files, and each of these would leave one behind.
  const left = path.join(tmp, 'ran.txt')
  const script = `import fs from 'node:fs'\nfs.appendFileSync(${JSON.stringify(left)}, import.meta.url + '\\n')\n`
  const folder = (name, cwd, args, want) => {
    const got = run(path.join(tmp, cwd), `--allow-fs=${tmp}`, ...args)
    const files = got.files.map((f) => f.file.replaceAll('\\', '/')).sort()
    const ran = fs.existsSync(left)
    fs.rmSync(left, { force: true })
    const right = Array.isArray(want) ? files.join() === want.join() && got.files.every((f) => f.ok) : !files.length && got.err.includes(want)
    say(right && (!ran || name.startsWith('whole')), name, `${files} ran=${ran} ${got.err}`)
  }
  const IT = from('expect, it') + PASS
  put('proj/package.json', '{"type":"module","devDependencies":{"vitest":"4.1.12"}}')
  put('proj/vitest.config.ts', "export default { test: { exclude: ['**/slow/**'] } }\n")
  for (const f of ['scripts/icons.mjs', 'src/index.ts', 'tools/x.js', 'src/slow/big.test.ts']) put(`proj/${f}`, script)
  for (const f of ['src/a.test.ts', 'src/ui/b.spec.tsx']) put(`proj/${f}`, IT)
  const both = ['src/a.test.ts', 'src/ui/b.spec.tsx']
  folder('test', 'proj', [], both)
  folder('test .', 'proj', ['.'], both)
  folder('test ./', 'proj', ['./'], both)
  folder('test src', 'proj', ['src'], both)
  folder('test . src names a file once', 'proj', ['.', 'src', 'src/a.test.ts'], both)
  folder('test src/ui', 'proj', ['src/ui'], [both[1]])
  folder('test . --include', 'proj', ['--include=*.spec.*', '.'], [both[1]])
  folder('test .. from inside', 'proj/src', ['..'], ['../src/a.test.ts', '../src/ui/b.spec.tsx'])
  folder('test proj from outside', '.', ['proj/src'], ['proj/src/a.test.ts', 'proj/src/ui/b.spec.tsx'])
  folder('test scripts of a vitest project', 'proj', ['scripts'], "is a test by the project's vitest config")
  put('other/package.json', '{"type":"module"}')
  put('other/scripts/icons.mjs', script)
  folder('test . with no test', 'other', ['.'], 'no *.test.* or *.spec.* file in .')
  folder('test other from outside, no test', '.', ['other'], 'no *.test.* or *.spec.* file in other')
  put('other/lib/a.test.mjs', "import assert from 'node:assert'\nassert.equal(1, 1)\n")
  put('other/lib/index.mjs', script)
  folder('test . of no vitest project', 'other', ['.'], ['lib/a.test.mjs'])
  folder('test lib', 'other', ['lib'], ['lib/a.test.mjs'])
  folder('whole: a plain folder of scripts', 'other', ['scripts'], ['scripts/icons.mjs'])
  folder('whole: scripts an include names', 'other', ['--include=icon*', '.'], ['scripts/icons.mjs'])
} finally {
  try {
    fs.rmSync(tmp, { recursive: true, force: true })
  } catch (e) {
    console.log(`left behind: ${tmp} (${e.code})`) // a run that hangs is still in there
  }
}
console.log(bad ? `${bad} failed` : 'all passed')
process.exit(bad ? 1 : 0)
