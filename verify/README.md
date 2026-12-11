# verify/ — the judge

Everything here is written against `docs/RUN-01.md` §4 (protocol), §5 (surface)
and §6 (finish lines), not against the implementation. One command runs every
finish line and prints one `PASS F<n> …` / `FAIL F<n> …` line per line, carrying
the number it actually saw.

```bash
wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && bash verify/check.sh'
wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && bash verify/check.sh --skip-build'   # reuse built binaries
```

Exit `0` only when every Wave A line (F1–F12, F14–F17) passes. F13 is Wave B: it is printed as a line
every run, and it gates only once `fixtures/svelte/` exists (RUN-01 §6: Wave B
starts after every F1–F12 line is green). Every command runs under `timeout`
(300 s per F-line, 1200 s for the two cold builds) so nothing can hang the gate.
A red line never stops the next one; all per-line output lands in
`.aetox-rt/tmp/verify/`, and `.aetox-rt/tmp/verify/failures.txt` keeps one line
per failure.

## The other scripts

| script | what it does |
|---|---|
| `check.sh` | the gate: builds, serves, then F1–F18 |
| `arena.ps1` | the arena: one MCP client, the same fixture and the same machine, aetox-rt against a resident node server (both node engines) — rows T1–T6 and T9; `-Rounds 3` is the default, `-AllowNoisy` measures during a build; the client and the node server are in `arena/` |
| `numbers.sh` | F10: Node beside aetox-rt, same inputs, same machine → `verify/numbers.txt` |
| `node-golden.sh` | prints / `--write`s / `--check`s `fixtures/golden/` from real Node |
| `serve.sh start\|stop\|probe` | the one HTTP server (`fixtures/api/httproot` on 127.0.0.1:8787); kills only the PID it owns |
| `measure.py` | wall time + peak RSS of a whole process tree, sampled every 2 ms |
| `probe.py` | reads what `aetox-rt` printed and answers one F-line question |
| `harness-svelte.sh` | F18: every `.svelte` of the harness frontend, preprocessed once on node, compiled by node and by aetox-rt on the same bytes → `fixtures/harness-svelte/golden.txt` |
| `mcp-agent.ps1` | the MCP surface, measured: two rounds of M1–M7 (call latency, ten sessions' RSS, audit parity, replay, timeout kill) with the command behind each number and a table at the end; fixtures and the SDK driver in `mcp-agent/` |
| `selftest.sh` | proves `probe.py` discriminates: 24 synthetic cases, known right answers |

`selftest.sh` is the reason to trust the gate: a parser that says yes to
everything passes none of its cases.

## The Node side

`/usr/bin/node` here is v22.22.1 **built without TypeScript support**
(`process.config.variables.node_use_amaro === false`), so
`node --experimental-strip-types` dies with `ERR_NO_TYPESCRIPT` on every file.
The oracle is therefore `.tools/node/bin/node` — official Node v22.22.1 with
amaro enabled. `check.sh` and `numbers.sh` hard-code that path and never fall
back to `/usr/bin/node`; if it is missing, F10/F12 say so instead of guessing.

Node's output is not re-derived on every gate run for the fixtures: it is
committed beside them in `fixtures/golden/<fixture>.out`, produced by

```bash
bash verify/node-golden.sh --write    # regenerate from Node
bash verify/node-golden.sh --check    # prove the stored goldens are still Node's
```

F12 does not use those files: it runs Node live for every fixture and `cmp`s
stdout bytes against `aetox-rt run` (rebuilt from the `ev:"out"` events, or
taken verbatim if the CLI prints a job's stdout directly). The stored goldens
are the independent record, and they cover things F12 cannot reach (F11's
package output, `throws.ts`).

## What each fixture proves

| fixture | proves | used by |
|---|---|---|
| `ts/hello.ts`, `ts/throws.ts` (throw on line 3), `ts/empty.ts` | a job runs; a failure is located on the `.ts` line the user wrote; startup cost | F2, F10 |
| `esm/` (10 files) | static import, re-export, dynamic `import()`, a cycle, top-level await, `import.meta.url` | F3, F12 |
| `strip/a01…a12` | the 12 accepted TS forms strip and run | F4, F12 |
| `strip/r01…r04` | enum / namespace / parameter property / decorator are refused **by name**, at file:line | F4 |
| `api/` (12 files, one per §5 group) | process, console, Buffer, fs, path, URL, timers, crypto, TextEncoder/Decoder, structuredClone, atob/btoa, fetch | F5, F12 |
| `perm/` (3 files) | one call each without its grant: `denied: net|fs|env <target>`, under 200 ms | F6 |
| `budget/` (9 passers + `zz-rss-hog.ts`) | the 1.2 GB job is killed alone with `reason:"rss"`, and the whole tree stays under 400 MB | F7 |
| `det/` (3 files) | fixed clock, fixed PRNG, fixed UUID, fixed ISO date — three runs identical | F8 |
| `isolation/` (19 + `zz-endless.ts`) | 19 pass, the endless one is a timeout, one host process | F9 |
| `pkg/pkg.ts` | `import 'magic-string'` resolves from `.aetox-rt/store` with no `node_modules` | F11 |
| `api/httproot/` | two static files with stable bodies for `fetch.ts` | F5, F12 |
| `namedapi/` (3 files) | a `node:` module and a named export this runtime lacks: the error names the API and offers Node (`run with node`), and the same file exits 0 on node | F15 |
| `writeback/write.mjs` | the files a job writes, byte for byte: text, an appended line, a nested directory, and a 256-byte Buffer with every byte value — both sides run in an empty directory and the trees are diffed | F16 |

Parity rule held by every fixture F12 touches: they print only strings and
numbers via `console.log`, never objects, timings, randomness or machine paths.

## Where RUN-01 left a hole, and how it was closed

1. **`test <dir>` output shape is not fixed by §4** (only `run`'s protocol is).
   `probe.py` is tolerant about *where* a field sits — top level, under
   `error`, under `summary`, under `loc` — and strict about the numbers: totals
   must equal the corpus size, every accepted file must have a pass line, every
   refused file must carry `unsupported-syntax:<what>` plus a `loc` inside
   `fixtures/strip` with `line > 0`. It never infers a pass from silence.
2. **The cycle fixture.** A module inside a cycle that reads the other's binding
   at evaluation time throws a TDZ `ReferenceError` when *it* is the entry — no
   single file can print and be runnable from both ends. So `cycle-a.ts` and
   `cycle-b.ts` only link and export, and `cycle.ts` prints the proof of both
   directions (`aSees=a->b bSees=b->a`).
3. **F8's diff.** Determinism is about program-visible output. `normalize`
   drops wall-clock and RSS fields (`ms`, `*_ms`, `*_mb`, `peak_heap`, `peak_rss`)
   and nothing else. `hosts` is kept on purpose: it is not a measurement, it is
   the invariant F9 asserts.
4. **`--allow-*` flags** go *before* the positional dir (`aetox-rt test --allow-fs=… dir/`);
   after the dir the CLI reads them as a second directory and exits 2. They are
   exactly the two the head fixed:
   `--allow-fs=<repo>/.aetox-rt/tmp` for `api/fs.ts`, `--allow-net=127.0.0.1:8787`
   for `api/fetch.ts`. No other fixture needs a grant.
5. **F5 vs F12.** The api corpus is compared to Node once; F5 fails if the
   corpus is not 12/12 green *or* if that comparison is not 12/12 identical.
6. **F11's golden** is real Node output: `magic-string` from the store's own
   `node_modules`, run by `.tools/node/bin/node` through a temporary
   `node_modules` symlink under `.aetox-rt/tmp/` (ESM ignores `NODE_PATH`).
   F11 also runs `aetox-rt run fixtures/pkg/pkg.ts` and compares stdout bytes,
   so "output equals Node's" does not depend on the runner echoing program
   output.
7. **F10's rows are not the same shape for both sides.** Node has no
   in-process test runner here, so its corpus row is N single-file runs (wall
   summed, RSS = the largest run); aetox-rt's row is one process for the whole
   corpus. The note column says so on every row, so nobody reads one as the
   other.
8. **`--max-rss=256MB` needs the tree, not the child.** `measure.py` sums VmRSS
   over the CLI, the Rust host and anything below them, every 2 ms.
9. **The `perm/` files are silent on purpose.** If a call is not denied the file
   still prints nothing and passes — which is exactly why F6 asserts *three*
   failures: a missing denial shows up as a count, never as a green line.
10. **Isolation is checked, not assumed.** Each `NN-case.ts` throws if the
    previous case's global is still visible. The check can never false-fail (a
    case that has not run yet also has no global) and it catches a shared
    context immediately.

## Regenerating

```bash
bash verify/node-golden.sh --write   # fixtures/golden/ from .tools/node
bash verify/numbers.sh               # F10 table
bash verify/selftest.sh              # the judge's own tests
```

### F13 — the svelte golden

`fixtures/golden/svelte.txt` is 21 lines from `fixtures/svelte/compile.mjs`
on node 22.22.1 with svelte 5.60.2 (the tree `npm install svelte@5.60.2` puts at
`.aetox-rt/node-svelte`, byte-identical to the copy in `.aetox-rt/store`):

    01-markup.svelte "import ..."      … 20 fixtures, the whole js.code …
    digest 11396                       total UTF-8 bytes of the 20 js.code strings

Each line is `basename`, one space, `JSON.stringify(js.code)` — the entire
compiled module, not a hash of it. JSON escapes every newline, so each module
stays on one physical line and the comparison is the full text, byte for byte.
There is no `node:crypto` in the driver: RUN-01 §5 lists `crypto.randomUUID`,
`getRandomValues` and `randomBytes` only, and a fixture does not get to grow the
surface — and the full text is stronger evidence than a digest anyway. The
`digest` line is a cheap aggregate; `probe.py f13` recomputes it from the 20
lines above, so a hand-edited golden fails.

Each fixture compiles with `{ generate: 'client', css: 'injected', dev: false }`
and `filename` is the bare basename, so the golden carries no absolute path.
`_child.svelte` is the child component of `08-child-component.svelte`; the
driver's `/^\d{2}-/` filter keeps it out of the 20.

Node resolves `svelte/compiler` from the importing file's folder, so the golden
run needs a `node_modules` beside the driver. `fixtures/svelte/node_modules/svelte`
is a symlink to the npm-installed tree for exactly that; it is a link, never a
second copy. Regenerate with:

```bash
cd .aetox-rt/node-svelte && ../../.tools/node/bin/node ../../fixtures/svelte/compile.mjs \
  > ../../fixtures/golden/svelte.txt
```

Two runs of that command were byte-identical (sha256 of the file
`f4f9232df9ab924676a4f183d142f3a24d5bbf0249c07ad143dfb0e9e7399a36`).

### F18 — the harness's own components

`docs/SPEC.md:95` asks for every `.svelte` file in the harness to compile
byte-identical to node. There are 309 of them (`desktop/frontend/src`), and
every one carries `<script lang="ts">`, so the comparison needs one shared
preprocessing step: `harness-svelte-pre.mjs` runs the harness's own
svelte-preprocess on node once, and both runtimes then compile those bytes.
Comparing across two different TypeScript strippers would compare strippers.

The work tree lives on ext4 (`$HOME/aetox-harness-svelte`): 309 compiled modules
are ~11 MB, and writing that to `/mnt/d` took a minute by itself. The golden is
one line per file — `<path> <bytes> <sha256>` — because the full text is
megabytes; the live comparison at gate time is still full text, and the golden
is the tripwire for a changed harness or compiler. It is a Wave B line like
F13: a machine without the harness tree records the reason instead of a green
line. The first run (7 Dec) found 284/285 identical; the one difference was a
comment placed after `case` instead of before it — the finding, and what was
ruled out, is `docs/reports/2026-12-07-f18-harness-svelte.md`. The golden was
re-taken on 12 Dec 2026 and the line is green: `309/309 identical — node
v22.22.1 and aetox-rt on svelte 5.57.3`. It is pinned to the frontend tree as of
12 Dec 02:58, and nothing regenerates it automatically — a frontend change shows
as `GOLDEN-DRIFT` until `--write` is run.

Nothing in `verify/` or `fixtures/` is generated at gate time except
`.aetox-rt/tmp/**` (logs, measurements, the api scratch dir).
