#!/usr/bin/env node
// Decides, file by file, whether `aetox-rt-tools test` and `vitest` agree.
//
//   node bench/parity.mjs --ours=<ndjson> --vitest=<json> [--allow=<path>]... [--verbose]
//   node bench/parity.mjs --selftest
//
// Both runners answer the same question about each test file - green or red - so
// pairing them gives four answers, and only two of those are a parity break:
//
//   same                 both green          (the shim and vitest agree it passes)
//   vitest-green-we-red  vitest passes, we fail   <- break
//   vitest-red-we-green  vitest fails, we pass    <- break
//   both-red             both fail
//
// A file vitest cannot pass either says nothing about the shim, which is why it
// has its own row and does not count. `differing=` is exactly the middle two,
// and it is the last line so a step can grep it.
//
// A file present on one side only is a corpus that changed size, not a verdict
// that moved: it is reported as missing and never as differing.
//
// The paths do not line up by themselves. The aetox-rt runner prints the path it
// was given (`src\test\x.test.ts`), vitest's json reporter prints an absolute
// path with forward slashes, and a second checkout differs at the front. So a
// file is keyed by its path with separators, "." / ".." segments, a drive letter
// and case normalised away, and pairing falls back to the longest shared tail at
// a segment boundary - `src/test/x.test.ts`, then `test/x.test.ts`, then the
// basename. A tail two files share is not used at all, so an ambiguous name is
// reported missing rather than paired with the wrong file.
//
// No dependency, on purpose: this number gates every step after it.

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const USAGE = [
  'usage: node bench/parity.mjs --ours=<ndjson> --vitest=<json> [--allow=<path>]... [--verbose]',
  '       node bench/parity.mjs --selftest',
].join('\n');

const CATEGORIES = ['same', 'vitest-green-we-red', 'vitest-red-we-green', 'both-red'];
const BREAKS = new Set(['vitest-green-we-red', 'vitest-red-we-green']);

// One key per file whatever shape the path arrived in, so the two sides compare.
function normPath(input) {
  let s = String(input ?? '').trim().replace(/^file:\/+/i, '').replace(/\\/g, '/');
  if (!s) return '';
  const drive = /^([a-zA-Z]):/.exec(s);
  const abs = s.startsWith('/');
  const segs = [];
  for (const seg of s.slice(drive ? 2 : 0).split('/')) {
    if (!seg || seg === '.') continue;
    if (seg === '..') {
      segs.pop();
      continue;
    }
    segs.push(seg.toLowerCase());
  }
  const body = segs.join('/');
  if (drive) return `${drive[1].toLowerCase()}:/${body}`;
  return abs ? `/${body}` : body;
}

// Every tail of a key starting on a path segment, longest first, the full key
// excluded - those are the names another checkout could have used for the file.
function suffixList(key) {
  const out = [];
  let i = key.indexOf('/');
  while (i >= 0) {
    const tail = key.slice(i + 1);
    if (tail) out.push(tail);
    i = key.indexOf('/', i + 1);
  }
  return out;
}

const firstLine = (s) => (String(s ?? '').split(/\r?\n/).find((l) => l.trim()) ?? '').trim();

function clip(s, n = 150) {
  const flat = String(s ?? '').replace(/\s+/g, ' ').trim();
  return flat.length > n ? `${flat.slice(0, n - 3)}...` : flat;
}

// aetox-rt: one `ev:"test"` line per file, `ok` is the verdict.
function loadOurs(path) {
  const map = new Map();
  for (const line of readFileSync(path, 'utf8').split(/\r?\n/)) {
    if (!line.trim()) continue;
    let e;
    try {
      e = JSON.parse(line);
    } catch {
      continue;
    }
    if (e.ev !== 'test' || !e.file) continue;
    const key = normPath(e.file);
    if (!key) continue;
    map.set(key, {
      key,
      file: String(e.file),
      pass: e.ok === true,
      code: e.ok === true ? 'ok' : String(e.code ?? ''),
      message: e.ok === true ? '' : firstLine(e.message),
    });
  }
  return map;
}

// vitest json reporter: `testResults[]` is one entry per file. Only passed and
// failed are verdicts; a skipped/pending suite is neither green nor red.
function loadVitest(path) {
  let doc;
  try {
    doc = JSON.parse(readFileSync(path, 'utf8').replace(/^\uFEFF/, ''));
  } catch (err) {
    throw new Error(`cannot read vitest json ${path}: ${err.message}`);
  }
  if (!Array.isArray(doc?.testResults)) throw new Error(`vitest json ${path} has no testResults[]`);
  const map = new Map();
  const ignored = [];
  for (const r of doc.testResults) {
    const name = r?.name ?? r?.file ?? r?.testFilePath ?? '';
    if (!name) continue;
    const status = String(r?.status ?? '');
    if (status !== 'passed' && status !== 'failed') {
      ignored.push({ file: String(name), status: status || '(none)' });
      continue;
    }
    const key = normPath(name);
    if (!key) continue;
    map.set(key, {
      key,
      file: String(name),
      pass: status === 'passed',
      status,
      message: status === 'failed' ? vitestMessage(r) : '',
    });
  }
  return { map, ignored };
}

function vitestMessage(r) {
  const own = firstLine(r?.message);
  if (own) return own;
  for (const a of r?.assertionResults ?? []) {
    if (a?.status !== 'failed') continue;
    for (const m of a.failureMessages ?? []) {
      const line = firstLine(m);
      if (line) return `${a.fullName ?? a.title ?? ''}: ${line}`.replace(/^: /, '');
    }
  }
  return '';
}

// Exact key first; then the longest tail no other unpaired file shares.
function pair(ours, vitest) {
  const pairs = [];
  const used = new Set();
  const tails = new Map();
  for (const key of vitest.keys()) {
    for (const t of suffixList(key)) {
      if (!tails.has(t)) tails.set(t, []);
      tails.get(t).push(key);
    }
  }

  const rest = [];
  for (const key of [...ours.keys()].sort()) {
    const v = vitest.get(key);
    if (v) {
      used.add(key);
      pairs.push({ key, ours: ours.get(key), vitest: v });
    } else {
      rest.push(key);
    }
  }

  const oursOnly = [];
  for (const key of rest) {
    let hit = null;
    for (const t of suffixList(key)) {
      const cands = tails.get(t);
      if (!cands) continue;
      const open = cands.filter((c) => !used.has(c));
      // Two files still share this tail: a shorter one can only be more shared.
      if (open.length > 1) break;
      if (open.length === 1) {
        hit = open[0];
        break;
      }
    }
    if (hit) {
      used.add(hit);
      pairs.push({ key, ours: ours.get(key), vitest: vitest.get(hit) });
    } else {
      oursOnly.push(ours.get(key).file);
    }
  }

  const vitestOnly = [...vitest.keys()]
    .filter((k) => !used.has(k))
    .sort()
    .map((k) => vitest.get(k).file);
  return { pairs, oursOnly, vitestOnly };
}

const padCell = (s, n) => String(s).padEnd(n);

function run(argv) {
  const opts = { allow: [], verbose: false };
  for (const a of argv) {
    const m = /^--([^=]+)=(.*)$/.exec(a);
    if (m) {
      if (m[1] === 'allow') opts.allow.push(m[2]);
      else opts[m[1]] = m[2];
      continue;
    }
    if (a === '--verbose' || a === '-v') opts.verbose = true;
  }
  if (!opts.ours || !opts.vitest) return { code: 2, text: USAGE, stats: null };

  const ours = loadOurs(opts.ours);
  const { map: vitest, ignored } = loadVitest(opts.vitest);
  const allow = opts.allow.map(normPath).filter(Boolean);
  const allowedBy = (p) =>
    allow.find((a) => [p.key, p.vitest.key].some((k) => k === a || k.endsWith(`/${a}`)));

  const { pairs, oursOnly, vitestOnly } = pair(ours, vitest);

  const rows = new Map(CATEGORIES.map((c) => [c, []]));
  const allowedRows = [];
  for (const p of pairs) {
    const cat =
      p.ours.pass === p.vitest.pass
        ? p.ours.pass
          ? 'same'
          : 'both-red'
        : p.vitest.pass
          ? 'vitest-green-we-red'
          : 'vitest-red-we-green';
    const rule = BREAKS.has(cat) ? allowedBy(p) : null;
    if (rule) {
      allowedRows.push({ ...p, cat, rule });
      continue;
    }
    rows.get(cat).push({ ...p, cat });
  }

  const differing = rows.get('vitest-green-we-red').length + rows.get('vitest-red-we-green').length;
  const stats = {
    same: rows.get('same').length,
    'vitest-green-we-red': rows.get('vitest-green-we-red').length,
    'vitest-red-we-green': rows.get('vitest-red-we-green').length,
    'both-red': rows.get('both-red').length,
    allowed: allowedRows.length,
    missingInVitest: oursOnly.length,
    missingInOurs: vitestOnly.length,
    ignored: ignored.length,
    matched: pairs.length,
    ours: ours.size,
    vitest: vitest.size,
    differing,
  };

  const L = [];
  const W = 21;
  const row = (name, n) => `${padCell(name, W)}${String(n).padStart(5)}`;
  L.push(`parity  ours=${opts.ours}  vitest=${opts.vitest}`);
  L.push(`files   ours=${stats.ours}  vitest=${stats.vitest}  matched=${stats.matched}`);
  L.push('');
  L.push(padCell('category', W) + 'files'.padStart(5));
  L.push(''.padEnd(W + 5, '-'));
  for (const c of CATEGORIES) L.push(row(c, stats[c]));
  L.push(row('allowed', stats.allowed));
  L.push(row('missing-in-vitest', stats.missingInVitest));
  L.push(row('missing-in-ours', stats.missingInOurs));
  L.push(row('ignored-in-vitest', stats.ignored));

  const listing = [];
  for (const c of ['vitest-green-we-red', 'vitest-red-we-green', 'both-red', 'same']) {
    const list = rows.get(c);
    if (!list.length || (c === 'same' && !opts.verbose)) continue;
    listing.push('', `${c} (${list.length})`);
    for (const p of list) {
      listing.push(`  ${p.ours.file}`);
      const oursSide = p.ours.pass
        ? 'pass'
        : `fail${p.ours.code ? ` ${p.ours.code}` : ''}  ${clip(p.ours.message)}`.trimEnd();
      listing.push(`      ours   : ${oursSide}`);
      listing.push(`      vitest : ${p.vitest.pass ? 'pass' : `fail  ${clip(p.vitest.message)}`.trimEnd()}`);
    }
  }
  if (allowedRows.length) {
    listing.push('', `allowed (${allowedRows.length}) - a break, silenced by --allow`);
    for (const p of allowedRows) listing.push(`  ${p.ours.file}   [${p.cat}] via ${p.rule}`);
  }

  const missing = (label, list) => {
    if (!list.length) return;
    const shown = opts.verbose ? list : list.slice(0, 5);
    listing.push('', `${label} (${list.length})`);
    for (const k of shown) listing.push(`  ${k}`);
    if (shown.length < list.length) listing.push(`  ... ${list.length - shown.length} more, --verbose lists all`);
  };
  missing('missing-in-vitest', oursOnly);
  missing('missing-in-ours', vitestOnly);
  if (ignored.length) {
    listing.push('', `ignored-in-vitest (${ignored.length}) - status is neither passed nor failed`);
    for (const e of opts.verbose ? ignored : ignored.slice(0, 5)) listing.push(`  ${e.file}  ${e.status}`);
    if (!opts.verbose && ignored.length > 5) listing.push(`  ... ${ignored.length - 5} more, --verbose lists all`);
  }
  if (listing.length) L.push(...listing);

  L.push('', `differing=${differing}`);
  return { code: differing > 0 ? 1 : 0, text: L.join('\n'), stats };
}

// ---------------------------------------------------------------- selftest

function selftest() {
  const dir = new URL('./fixtures/parity/', import.meta.url);
  const fixture = (name) => fileURLToPath(new URL(name, dir));
  const out = [];
  let pass = 0;
  let fail = 0;
  const check = (what, got, want) => {
    const ok = JSON.stringify(got) === JSON.stringify(want);
    if (ok) pass++;
    else fail++;
    out.push(`  ${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `  got=${JSON.stringify(got)} want=${JSON.stringify(want)}`}`);
  };

  for (const [input, want] of [
    ['src\\test\\x.test.ts', 'src/test/x.test.ts'],
    ['./src/test/./x.test.ts', 'src/test/x.test.ts'],
    ['src/a/../test/x.test.ts', 'src/test/x.test.ts'],
    ['D:\\Work\\Parity\\src\\test\\X.test.ts', 'd:/work/parity/src/test/x.test.ts'],
    ['/home/ci/parity/src/test/x.test.ts', '/home/ci/parity/src/test/x.test.ts'],
  ]) {
    check(`normPath(${JSON.stringify(input)})`, normPath(input), want);
  }

  const base = run([`--ours=${fixture('ours.ndjson')}`, `--vitest=${fixture('vitest.json')}`]);
  out.push('', base.text, '');
  check('fixture: same', base.stats.same, 1);
  check('fixture: vitest-green-we-red', base.stats['vitest-green-we-red'], 1);
  check('fixture: vitest-red-we-green', base.stats['vitest-red-we-green'], 1);
  check('fixture: both-red', base.stats['both-red'], 1);
  check('fixture: missing-in-vitest', base.stats.missingInVitest, 1);
  check('fixture: missing-in-ours', base.stats.missingInOurs, 1);
  check(
    'fixture: ours-only file lands under missing-in-vitest',
    base.text.includes('missing-in-vitest (1)\n  src\\test\\oursOnly.test.ts'),
    true,
  );
  check(
    'fixture: vitest-only file lands under missing-in-ours',
    base.text.includes('missing-in-ours (1)\n  src/test/vitestOnly.test.ts'),
    true,
  );
  check('fixture: ignored-in-vitest', base.stats.ignored, 1);
  check('fixture: matched', base.stats.matched, 4);
  check('fixture: differing', base.stats.differing, 2);
  check('fixture: exit on differing', base.code, 1);
  check('fixture: last line is differing=', base.text.split('\n').at(-1), 'differing=2');

  const one = run([
    `--ours=${fixture('ours.ndjson')}`,
    `--vitest=${fixture('vitest.json')}`,
    '--allow=src/test/weRed.test.ts',
  ]);
  check('allow one: differing drops by one', one.stats.differing, 1);
  check('allow one: allowed counted', one.stats.allowed, 1);
  check('allow one: still exits 1', one.code, 1);

  const two = run([
    `--ours=${fixture('ours.ndjson')}`,
    `--vitest=${fixture('vitest.json')}`,
    '--allow=src\\test\\weRed.test.ts',
    '--allow=weGreen.test.ts',
  ]);
  check('allow both: differing', two.stats.differing, 0);
  check('allow both: exit 0', two.code, 0);

  const noArgs = run([]);
  check('no args: usage exit 2', [noArgs.code, noArgs.text === USAGE], [2, true]);

  out.push(fail ? `selftest: FAILED (${fail} failed, ${pass} passed)` : `selftest: OK (${pass} checks)`);
  return { code: fail ? 1 : 0, text: out.join('\n') };
}

// ---------------------------------------------------------------- main

const argv = process.argv.slice(2);
let result;
try {
  result = argv.includes('--selftest')
    ? selftest()
    : run(argv);
} catch (err) {
  process.stderr.write(`parity: ${err.message}\n`);
  process.exit(2);
}
process.stdout.write(result.text + '\n');
process.exit(result.code);
