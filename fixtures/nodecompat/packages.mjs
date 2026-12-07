// A smoke import of every package the harness frontend has installed, one
// `import()` each, so a missing builtin or surface shows up as a name instead
// of as "the project does not run". Run from the frontend's directory with that
// tree granted; the summary line counts what loaded.
import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';

const root = process.cwd() + '/node_modules';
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

let ok = 0;
const failed = [];
for (const name of names) {
  const dir = join(root, name);
  // Only packages with a package.json: a stray directory is not a package.
  if (!existsSync(join(dir, 'package.json'))) continue;
  let type = 'esm';
  try {
    const pkg = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
    if (pkg.type !== 'module' && !pkg.exports && !pkg.module) type = 'cjs';
  } catch (e) {
    type = 'unreadable';
  }
  try {
    await import(name);
    ok += 1;
  } catch (err) {
    failed.push(name + ' ' + (err && err.message ? String(err.message).slice(0, 80) : String(err)));
  }
}
console.log('packages ' + names.length + ' imported ' + ok + ' failed ' + failed.length);
for (const f of failed.slice(0, 200)) console.log('fail ' + f);
