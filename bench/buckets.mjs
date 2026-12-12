#!/usr/bin/env node
// Groups the files a run failed by what went wrong, not by which file it was.
//
//   node bench/buckets.mjs [--ndjson=<file>] [--out=<file>] [--top=10]
//
// One line per file is the runner's contract (`ev:"test"`), so a bucket counts
// files, not failures inside one file. The key is (code, message, first stack
// frame), with the parts that only say *where* it happened taken out:
//
//   - the vitest test name that prefixes a `code:"tests"` message
//     ("<suite> > <test>: <what threw>"), found by walking the ": " joins left
//     to right to the first one whose tail starts like an error — a test name
//     is prose, and prose does not start with "Cannot" or "expected";
//   - the values inside that error that differ per file: quoted strings,
//     numbers, `#<Object>`'s class, the property in a "Cannot set property" —
//     the shape of a failure is what files share;
//   - the line:col and port numbers a stack frame carries.
//
// Without that, 151 files that die on a handful of exceptions come out as 143
// buckets of one file each, which answers nothing.

import { readFileSync, writeFileSync } from 'node:fs';

const opts = new Map();
for (const a of process.argv.slice(2)) {
  const m = /^--([^=]+)=(.*)$/.exec(a);
  if (m) opts.set(m[1], m[2]);
}
const ndjson = opts.get('ndjson') ?? '.aetox-rt/tmp/gate1.ndjson';
const out = opts.get('out') ?? '.aetox-rt/tmp/gate1-buckets.txt';
const top = Number(opts.get('top') ?? 10);

// What a thrown error's text starts with. A test name never does.
const ERROR_START =
  /^(\p{Lu}\w*Error|Error\b|DOMException|AssertionError|expected\b|Unable to\b|Failed to\b|Cannot\b|Illegal\b|Invalid\b|Timed out\b|Test timed out|Maximum call stack|Snapshot\b|not\b|is not\b|[a-z]\w* is not (a function|defined))/u;

// The values a failure carries that differ per file.
function normalize(s) {
  return s
    .replace(/127\.0\.0\.1:\d+/g, '127.0.0.1:PORT')
    .replace(/localhost:\d+/g, 'localhost:PORT')
    .replace(/:\d+:\d+/g, ':N:N')
    .replace(/#<\w+>/g, '#<T>')
    .replace(/\bproperty \w+/g, 'property P')
    .replace(/'[^']*'/g, "'S'")
    .replace(/"[^"]*"/g, '"S"')
    .replace(/\b\d+(?:\.\d+)?(?:ms|px)?\b/g, 'N')
    .replace(/\s+/g, ' ')
    .trim();
}

function failureText(line) {
  let i = -1;
  for (;;) {
    i = line.indexOf(': ', i + 1);
    if (i < 0) return line;
    const tail = line.slice(i + 2);
    if (ERROR_START.test(tail)) return tail;
  }
}

const rows = [];
for (const line of readFileSync(ndjson, 'utf8').split(/\r?\n/)) {
  if (!line.trim()) continue;
  let e;
  try {
    e = JSON.parse(line);
  } catch {
    continue;
  }
  if (e.ev !== 'test' || e.ok) continue;
  const parts = String(e.message ?? '').split(/\r?\n/);
  const head = normalize(failureText(parts[0] ?? ''));
  let frame = '';
  for (const p of parts.slice(1)) {
    if (/^\s+at /.test(p)) {
      frame = normalize(p.trim());
      break;
    }
  }
  const key = `${e.code} :: ${head}` + (frame ? ` @@ ${frame}` : '');
  rows.push({ key, file: e.file });
}

const groups = new Map();
for (const r of rows) {
  if (!groups.has(r.key)) groups.set(r.key, []);
  groups.get(r.key).push(r.file);
}
const ordered = [...groups.entries()].sort((a, b) => b[1].length - a[1].length || a[0].localeCompare(b[0]));

const lines = [
  `# buckets: ${ordered.length} distinct, from ${rows.length} failing files`,
  `# source: ${ndjson}`,
  '',
];
ordered.slice(0, top).forEach(([key, files], i) => {
  lines.push(`${String(i + 1).padStart(2)}. ${String(files.length).padStart(4)} files  ${key}`);
  lines.push(`     e.g. ${files[0]}`);
});
const text = lines.join('\n') + '\n';
writeFileSync(out, text);
process.stdout.write(text);
