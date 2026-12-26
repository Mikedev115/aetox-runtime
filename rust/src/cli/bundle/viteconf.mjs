// Runs a project's vite or vitest config and prints what a test run needs of it.
//
// argv: the config as one bundle, the project, "scan" or "". Packages are
// stand-ins in that bundle (viteconf.rs): a config calls its plugins, and all a
// test run wants from a package's plugin is that the call does not fail. Hooks
// the config writes itself are real, and are asked here.
import fs from "node:fs"
import path from "node:path"

const [bundle, root] = process.argv.slice(2)
process.env.VITEST = "true"
process.env.NODE_ENV ??= "test"
process.env.MODE ??= "test"

const mod = await import("file:///" + bundle.replaceAll("\\", "/").replace(/^\//, ""))
let c = mod.default?.default ?? mod.default
if (typeof c === "function") c = c({ mode: "test", command: "serve", isSsrBuild: false, isPreview: false })
c = (await c) ?? {}

const plain = (v) => (typeof v === "function" && v[Symbol.for("aetox.stub")] ? undefined : v)
const list = (v) => (v === undefined || v === null ? [] : Array.isArray(v) ? v : [v]).map(plain).filter((s) => typeof s === "string")
const test = plain(c.test) ?? {}
const options = {}
for (const k of ["testTimeout", "retry", "clearMocks", "mockReset", "restoreMocks", "unstubEnvs", "unstubGlobals"]) {
  if (typeof test[k] === "number" || typeof test[k] === "boolean") options[k] = test[k]
}
for (const [k, v] of Object.entries(plain(test.env) ?? {})) if (typeof v === "string") (options.env ??= {})[k] = v
const out = {
  options,
  vitest: plain(c.test) !== undefined,
  globals: test.globals === true,
  passWithNoTests: test.passWithNoTests === true,
  setupFiles: list(test.setupFiles),
  environment: typeof test.environment === "string" ? test.environment : "",
  include: list(test.include),
  exclude: list(test.exclude),
  define: {},
  alias: [],
  exact: {},
  dedupe: list(c.resolve?.dedupe),
  hooks: false,
}
for (const [k, v] of Object.entries(plain(c.define) ?? {})) out.define[k] = typeof v === "string" ? v : JSON.stringify(v)

const alias = (a) => {
  a = plain(a)
  if (Array.isArray(a)) for (const e of a) one(e?.find, e?.replacement)
  else for (const [k, v] of Object.entries(a ?? {})) one(k, v)
}
const one = (find, to) => {
  if (typeof to !== "string") return
  if (find instanceof RegExp) out.alias.push({ find: find.source, flags: find.flags, regex: true, to })
  else if (typeof find === "string") out.alias.push({ find, regex: false, to })
}
alias(test.alias)
alias(c.resolve?.alias)

// Hooks written in the config: every name the project imports is put to them.
const plugins = []
const flat = async (p) => {
  p = await p
  if (Array.isArray(p)) for (const x of p) await flat(x)
  else if (p && typeof p === "object" && !p[Symbol.for("aetox.stub")]) plugins.push(p)
}
await flat(plain(c.plugins) ?? [])
const hooks = plugins
  .filter((p) => p.resolveId && (p.apply === undefined || p.apply === "serve"))
  .sort((a, b) => (b.enforce === "pre") - (a.enforce === "pre") || (a.enforce === "post") - (b.enforce === "post"))
  .map((p) => [p, typeof p.resolveId === "function" ? p.resolveId : p.resolveId.handler])
if (hooks.length) {
  out.hooks = true
  const seen = new Map()
  const names = /(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*|\bvi\s*\.\s*(?:do)?[mM]ock\s*\(\s*(?:import\s*\(\s*)?)(["'])([^"'\n]+)\1/g
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name)
      if (e.isDirectory()) {
        if (!["node_modules", "dist", "build", "coverage"].includes(e.name) && !e.name.startsWith(".")) walk(p)
      } else if (/\.([cm]?[jt]sx?|svelte|vue)$/.test(e.name)) {
        for (const m of fs.readFileSync(p, "utf8").matchAll(names)) if (!seen.has(m[2])) seen.set(m[2], p)
      }
    }
  }
  walk(root)
  const nope = () => null
  const ctx = { resolve: nope, warn: nope, error: (e) => { throw new Error(String(e?.message ?? e)) }, addWatchFile: nope, getModuleInfo: nope, meta: {}, environment: { name: "ssr", config: { consumer: "server" } } }
  for (const [name, from] of seen) {
    for (const [p, h] of hooks) {
      let r = null
      try { r = await h.call(ctx, name, from, { attributes: {}, custom: {}, isEntry: false, ssr: true }) } catch {}
      const id = typeof r === "string" ? r : r?.id
      if (typeof id !== "string") continue
      // A virtual module lives in a load hook, which this does not run.
      if (!id.startsWith("\0") && path.isAbsolute(id) && fs.existsSync(id.split("?")[0])) out.exact[name] = id.split("?")[0]
      break
    }
  }
}
console.log(JSON.stringify(out))
