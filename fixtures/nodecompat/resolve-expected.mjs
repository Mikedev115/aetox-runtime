// What Node answers for every package the harness frontend has installed: the
// path `require.resolve` gives and the one `import.meta.resolve` gives, one
// JSON object per line. The list is the one `packages.mjs` walks — same
// enumeration, same order — so a row here is a row there.
//
// Run it from the frontend directory, through `-e` so the resolving module's
// own location is the directory the command ran in:
//
//   Push-Location D:\Aetox\Aetox\desktop\frontend
//   node --input-type=module -e (Get-Content D:\Aetox\aetox-runtime\fixtures\nodecompat\resolve-expected.mjs -Raw)
//
// `verify/resolve-diff.ps1` runs exactly that and compares the result with
// `aetox-rt --resolve`.
import { readdirSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = process.cwd() + '/node_modules';
// A require rooted in this directory, which is what `node -e "require.resolve(n)"`
// answers when run from here.
const here = createRequire(process.cwd() + '/@aetox-resolve-expected.js');

const names = [];
for (const entry of readdirSync(root)) {
  if (entry.startsWith('.')) continue;
  if (entry.startsWith('@')) {
    for (const sub of readdirSync(join(root, entry))) {
      if (!sub.startsWith('.')) names.push(entry + '/' + sub);
    }
    continue;
  }
  names.push(entry);
}

function why(e) {
  const code = e && e.code ? String(e.code) : '';
  const msg = e && e.message ? String(e.message).split('\n')[0].slice(0, 120) : String(e);
  return code ? code + ': ' + msg : msg;
}

for (const name of names) {
  const row = {
    name,
    package: existsSync(join(root, name, 'package.json')),
    require: null,
    import: null,
    requireError: null,
    importError: null,
  };
  try {
    row.require = here.resolve(name);
  } catch (e) {
    row.requireError = why(e);
  }
  try {
    const url = import.meta.resolve(name);
    row.import = url.startsWith('file:') ? fileURLToPath(url) : url;
  } catch (e) {
    row.importError = why(e);
  }
  console.log(JSON.stringify(row));
}
