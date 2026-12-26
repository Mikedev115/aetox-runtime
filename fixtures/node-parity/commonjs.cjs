// What a CommonJS file knows about itself.
const path = require('path'), fs = require('fs'), os = require('os')
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cjs-'))
const put = (n, s) => { const f = path.join(dir, n); fs.writeFileSync(f, s); return f }
const kid = put('kid.js', 'module.exports = { main: require.main === module, parent: module.parent && path(module.parent.filename), loaded: module.loaded, n: (global.n = (global.n || 0) + 1) }; function path(p) { return require("path").basename(p) }')
console.log(this === module.exports, require.main === module, module.id, module.parent, path.basename(module.filename), module.loaded)
console.log(require(kid), require(kid) === require(kid))
delete require.cache[require.resolve(kid)]
console.log(require(kid).n, Object.keys(require.cache).map((f) => path.basename(f)))
class Odd extends Error {}
global.Odd = Odd
const bad = put('bad.js', 'const e = new Odd("as it is"); e.extra = 7; throw e')
try { require(bad) } catch (e) { console.log(e instanceof Odd, e.message, e.extra, bad in require.cache) }
const j = put('a.json', '{"a":1}')
require(j).a = 2
console.log(require(j), typeof require('module').createRequire(kid).resolve)
try { require('./nowhere') } catch (e) { console.log(e.code) }
fs.rmSync(dir, { recursive: true })
const M = require('module'), vm = require('vm')
const m = new M('made'); m._compile('module.exports = { sep: require("path").sep, up: typeof __dirname, self: this === exports }', path.join(dir, 'made.js'))
console.log(m.exports, M.Module === M, typeof M._extensions['.js'])
console.log(vm.compileFunction('return a + b', ['a', 'b'])(1, 2))
