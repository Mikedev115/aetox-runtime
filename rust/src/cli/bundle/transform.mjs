// Compiles one batch of svelte sources inside the aetox-rtd host and prints the
// result as one JSON array on stdout, in the order the batch listed them.
//
// Two shapes arrive here: components (*.svelte, compiled to a client component)
// and rune modules (*.svelte.ts / *.svelte.js, compiled as plain modules). The
// batch file is the last argument; sources travel inside it rather than on argv
// so a component with any character in it cannot change the command.
import { compile, compileModule, VERSION } from 'svelte/compiler'
import { readFileSync } from 'node:fs'

// `--version`: what compiler_version() in svelte.rs asks before it trusts an
// on-disk cache entry — a component compiled by another compiler version can
// name helpers this one's svelte/internal/client does not export.
if (process.argv[process.argv.length - 1] === '--version') {
  console.log(VERSION)
  process.exit(0)
}

const batchPath = process.argv[process.argv.length - 1]
const items = JSON.parse(readFileSync(batchPath, 'utf8'))
const results = []

for (const item of items) {
  try {
    if (item.kind === 'module') {
      const r = compileModule(item.source, { filename: item.file, dev: item.dev === true })
      results.push({
        file: item.file,
        code: r.js.code,
        css: '',
        warnings: (r.warnings || []).map((w) => (w.code ? w.code + ': ' : '') + w.message),
        compiler: VERSION,
      })
      continue
    }
    const r = compile(item.source, {
      filename: item.file,
      generate: 'client',
      dev: item.dev === true,
    })
    results.push({
      file: item.file,
      code: r.js.code,
      css: r.css ? r.css.code : '',
      warnings: (r.warnings || []).map((w) => (w.code ? w.code + ': ' : '') + w.message),
      compiler: VERSION,
    })
  } catch (e) {
    // svelte's CompileError carries start/end; a message without the line
    // sends the reader hunting through a 300-line component.
    const at = e && e.start ? ` at ${item.file}:${e.start.line}:${e.start.column}` : ''
    results.push({ file: item.file, error: String((e && e.message) || e) + at })
  }
}

console.log(JSON.stringify(results))
