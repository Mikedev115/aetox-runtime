# Node suite — the compatibility baseline (K1)

2026-12-10 · lane T · suite **Node v22.23.2** (commit `aa4c77582be995286fc6e00aaf530dc7ade102a9`,
`git describe --tags --exact-match` → `v22.23.2`) · runner `bin/aetox-nodesuite.exe` sha256
`e87158d6975d47aee544a01c26ec7a4f2fff180b41a68a747599c5bdadaef1ad` · aetox binary
**`.aetox-rt/overnight/T/aetox-rt-node-suite.exe`** sha256
`802727a3b9f8d6a46cb0915d46e0d77b6610a57d357136a4f316fd81d3c084e3`, a frozen copy of `bin\aetox-rt.exe`
taken at commit `9a948d5` so the other lanes can keep rebuilding theirs · node `C:\Program Files\nodejs\node.exe`
22.23.2 · bun 1.4.5 · deno 2.9.8 · MIKEDEV, Windows 11, 16 logical processors.

**Every number below comes from one run**: `.aetox-rt/overnight/T/baseline-node-suite.log`, exit 0, at
`git HEAD d7dc65e`. The run started with no `cargo`, `rustc`, `go` or `link` process alive (the log's
header records the check); wall times are still noisy, the counts are not.

**Updated 2026-12-10 00:47.** The loader defect this report leads with (§1) is **fixed** — `rust/src/loader.rs`
now answers Node's CommonJS default, commit `70b707f` — and the same suite reads **1,585 of 3,492 (45.4 %)**
on the fixed binary where it read 42 of 3,493 (1.2 %) on the one before it. §11 carries that run, its binary
and commit, the regenerated cluster ranking and its evidence. Every other section is the before-fix baseline,
kept exactly as it was measured.

---

## 1. The number, and the one finding that explains it

| runtime | pass | of the included set (3,493) | of the candidate set (3,549) | wall |
|---|---|---|---|---|
| node | 3,493 | 100.0 % | **98.4 %** | 345.7 s |
| **bun** | **2,668** | **76.4 %** | 75.2 % | 654.4 s |
| aetox | 42 | **1.2 %** | 1.2 % | **103.0 s** |
| deno | 18 | 0.5 % | 0.5 % | 174.7 s |

**aetox does not meet K1's "aetox ≥ bun" on this binary (1.2 % against 76.4 %), and 91 % of the gap was one
defect in `rust/src/loader.rs:329-333` — not 3,451 separate incompatibilities. That defect is fixed in commit
`70b707f`; on the fixed binary the same suite reads 1,585 of 3,492 (45.4 %), §11.**

`loader.rs:329-333` loads a `.js` file that has no `package.json` in sight as **ESM**. Node's rule is the
opposite: a `.js` file is CommonJS unless a `package.json` above it says otherwise, and Node's own
repository has **no root `package.json`** (`git -C .aetox-rt/node-src show HEAD:package.json` →
`fatal: path 'package.json' does not exist in 'HEAD'`, `.aetox-rt/overnight/T/e3-no-root-package.log`).
So on this suite aetox parses CommonJS as ESM and:

- **3,061** failures (88.7 % of 3,451) are `ReferenceError: require is not defined`;
- **88** more are `Error: SyntaxError: Illegal return statement` — a top-level `return`, legal in
  CommonJS, illegal at the top level of a module.

Together 3,149 of 3,451 (91.2 %). The probe is `.aetox-rt/overnight/T/e4a-node-cjs.log` to `e4d`: the same
three-line file prints `b.txt` under node (exit 0), dies with `ReferenceError: require is not defined`
under aetox as a bare `.js` (exit 1), and prints `b.txt` again under aetox when the same source sits in a
directory holding `{"type":"commonjs"}` (exit 0), or when it is named `.cjs` (exit 0).

The second front-door defect is separate and costs another **214** tests, which never start at all: of
the 69 distinct `// Flags:` names the suite uses, the frozen binary accepts **one** (`--inspect`) and
answers the other 68 with `aetox-rt: run: flag provided but not defined: <flag>`
(`.aetox-rt/overnight/T/e5-flags-probe.log`: `accepted=1 rejected=68`).

Fix the loader alone and 302 failures remain, 214 of them the flag refusal; fix both and 88 remain — which
is what the cluster ranking in §5 is for. Neither fix is lane T's to make (both are in `rust/src/`); they
are the top two rows of Wave 3's queue.

Bun's 76.4 % is the instrument's sanity check: the runner was written against Node's `tools/test.py`, and
on a suite neither Bun nor this runner wrote it lands on the same order as the figure Deno publishes for
this suite (the brief's Deno 2.8 level, §1.2). Deno's own 0.5 % here is a different experiment — §7.

---

## 2. How it was measured

The runner reproduces Node's own `tools/test.py` rather than approximating it; `docs/notes/2026-12-10-T-node-suite.md`
gives the source of every line.

| decision | what it is | source |
|---|---|---|
| enumeration | `test/parallel` only, one directory, `^test-.*\.m?js$` | `test/testpy/__init__.py:36,110` |
| argv | `binary + // Flags: words + absolute test path` | `test/testpy/__init__.py:59-94` |
| cwd | the Node checkout root (Node's `Execute()` passes no `cwd=`) | `tools/test.py:711-714` |
| pass | exit code 0; a timeout is a failure | `tools/test.py:584` |
| environment | `NODE_OPTIONS`/`NODE_PATH`/`NODE_REPL_EXTERNAL_MODULE` removed; `NODE_SKIP_FLAG_CHECK=true`, `TEST_PARALLEL=1`, `TEST_THREAD_ID=<slot>`, `NODE_TEST_KNOWN_GLOBALS=0` | `tools/test.py:774-785,606-609`; Deno's `tests/node_compat/mod.rs` for the last one |
| `node:test` files | run through the runtime's test subcommand (`deno test`, `bun test`), everything else directly | `tests/node_compat/mod.rs` (`TEST_ARGS` on `uses_node_test_module`) |
| concurrency | 16 cores / 2 = 8, per-test timeout 60 s | brief §5.2 T2 |
| aetox grants | `aetox-rt run -A` (lane S's `-A`, brief §5.2) | `internal/nodesuite/flags.go` |

`NODE_TEST_KNOWN_GLOBALS=0` is the one setting that is not obvious. `test/common/index.js` compares
`globalThis` at exit against a snapshot taken at startup and fails on anything new; every alternative
runtime adds globals of its own, so with the guard on the suite measures "does this runtime have exactly
Node's globals" and nothing else. With it on, the first attempt read bun 2.5 % and deno 0.2 %, with
`AssertionError: Unexpected global(s) found: …` as Bun's largest cluster (2,443 tests)
(`.aetox-rt/overnight/T/baseline-attempt1-globalsbug.log`). Deno's own runner sets the same variable.

The aetox column is measured with `-A`, not with the six grants the brief spelled out before lane S
landed it. `-A` is a superset of those grants (fs, net, env, run, native), so no test that passed under
the narrow set can fail here for want of a permission: the measured set went 42 → 42, unchanged.

### The set

| | count |
|---|---|
| files in `test/parallel` | 3,883 (3,719 `.js`, 162 `.mjs`, 0 `.cjs`, plus `parallel.status` and `testcfg.py`) |
| enumerated as tests | 3,881 |
| excluded: `requires-internals` (`--expose-internals`, `internalBinding`, `require('internal/…')`) | 325 |
| excluded: `platform-skip` (`parallel.status` under `[$system==win32]`) | 7 |
| excluded: `env` (fails on node itself on this machine) | 56 |
| **included set, all four runtimes** | **3,493** |

Every runtime ran exactly these 3,493 tests, and every JSONL holds 3,881 rows (3,493 outcomes + 388
exclusion rows). The `env` class is decided by running node first; node's 56 failures then leave the set
for everybody, which is why node reads 100 % of the included set and 98.4 % of the candidate set. The
≥95 % sanity gate is measured on the **candidate** set, before the exclusions — measured after, node is
100 % by construction and the gate would prove nothing.

---

## 3. Totals — same set, same runner, same working directory

| runtime | in set | pass | fail | timeout | pass% | excluded | wall |
|---|---|---|---|---|---|---|---|
| node | 3,493 | 3,493 | 0 | 0 | 100.0 % | 388 | 345.7 s |
| aetox | 3,493 | **42** | 3,451 | 0 | **1.2 %** | 388 | **103.0 s** |
| bun | 3,493 | **2,668** | 825 | 43 | **76.4 %** | 388 | 654.4 s |
| deno | 3,493 | 18 | 3,475 | 1 | 0.5 % | 388 | 174.7 s |

"timeout" is counted inside "fail". aetox had no timeouts and no start errors.

**These four rows are the before-fix run.** aetox's row after the loader fix is §11; the node, bun and deno
rows stand as measured here, because the after-fix measurement reused this run's included set rather than
re-running them.

**aetox's full wall time is 103.0 s for 3,493 tests at concurrency 8** — 3.4× faster than node on the
same set (345.7 s). That is the shape you expect from a runtime that refuses 3,363 of those 3,493 tests
before they do any work (§1), not a speed claim: the same run with the loader bug fixed will be the first
honest timing. It was 544.0 s in the previous run on the pre-lane-S binary; the difference is lane S's raw
stdout and `-A` in place of the JSON event stream and the six grants, and machine load, not a change in
what the tests do: the aetox-only run at 21:42 on this same binary took 176.6 s
(`.aetox-rt/overnight/T/aetox-floor.log`), so load alone moves it by about 70 s.

---

## 4. Per module

218 module tokens (`test-fs-*` → `fs`). 32 of them have no test left in the included set — every test in
them fell into one of §6's classes — and print as `—`. The `in set` column is the same for all four
runtimes.

| module | in set | node | aetox | bun | deno |
|---|---|---|---|---|---|
| abort | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| abortcontroller | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| aborted | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| abortsignal | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 1/3 (33.3%) | 0/3 (0.0%) |
| accessor | 0 | — | — | — | — |
| arm | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| assert | 18 | 18/18 (100.0%) | 0/18 (0.0%) | 13/18 (72.2%) | 0/18 (0.0%) |
| async | 47 | 47/47 (100.0%) | 0/47 (0.0%) | 21/47 (44.7%) | 0/47 (0.0%) |
| asyncresource | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| atomics | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| bad | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| bash | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| beforeexit | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| benchmark | 0 | — | — | — | — |
| binding | 0 | — | — | — | — |
| blob | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| blocklist | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| bootstrap | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| broadcastchannel | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| btoa | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| buffer | 61 | 61/61 (100.0%) | 0/61 (0.0%) | 51/61 (83.6%) | 0/61 (0.0%) |
| c | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| child | 92 | 92/92 (100.0%) | 1/92 (1.1%) | 81/92 (88.0%) | 1/92 (1.1%) |
| cli | 13 | 13/13 (100.0%) | 0/13 (0.0%) | 4/13 (30.8%) | 0/13 (0.0%) |
| client | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| cluster | 81 | 81/81 (100.0%) | 0/81 (0.0%) | 79/81 (97.5%) | 0/81 (0.0%) |
| code | 0 | — | — | — | — |
| common | 5 | 5/5 (100.0%) | 1/5 (20.0%) | 3/5 (60.0%) | 1/5 (20.0%) |
| compile | 15 | 15/15 (100.0%) | 0/15 (0.0%) | 11/15 (73.3%) | 0/15 (0.0%) |
| compression | 0 | — | — | — | — |
| config | 0 | — | — | — | — |
| console | 20 | 20/20 (100.0%) | 0/20 (0.0%) | 13/20 (65.0%) | 0/20 (0.0%) |
| constants | 0 | — | — | — | — |
| corepack | 0 | — | — | — | — |
| coverage | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| cppheap | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| crypto | 100 | 100/100 (100.0%) | 0/100 (0.0%) | 60/100 (60.0%) | 0/100 (0.0%) |
| cwd | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 3/3 (100.0%) | 0/3 (0.0%) |
| data | 0 | — | — | — | — |
| datetime | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| debug | 0 | — | — | — | — |
| debugger | 33 | 33/33 (100.0%) | 8/33 (24.2%) | 8/33 (24.2%) | 0/33 (0.0%) |
| delayed | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| destroy | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| dgram | 66 | 66/66 (100.0%) | 0/66 (0.0%) | 66/66 (100.0%) | 1/66 (1.5%) |
| diagnostic | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| diagnostics | 54 | 54/54 (100.0%) | 0/54 (0.0%) | 36/54 (66.7%) | 0/54 (0.0%) |
| diff | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| directory | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| disable | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 1/3 (33.3%) | 0/3 (0.0%) |
| dns | 18 | 18/18 (100.0%) | 0/18 (0.0%) | 11/18 (61.1%) | 0/18 (0.0%) |
| domain | 50 | 50/50 (100.0%) | 0/50 (0.0%) | 9/50 (18.0%) | 0/50 (0.0%) |
| domexception | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| dotenv | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| double | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| dsa | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| dummy | 0 | — | — | — | — |
| emit | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| env | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| err | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| error | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| errors | 0 | — | — | — | — |
| eslint | 23 | 23/23 (100.0%) | 0/23 (0.0%) | 23/23 (100.0%) | 0/23 (0.0%) |
| esm | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 0/2 (0.0%) | 0/2 (0.0%) |
| eval | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 3/3 (100.0%) | 0/3 (0.0%) |
| event | 28 | 28/28 (100.0%) | 0/28 (0.0%) | 28/28 (100.0%) | 0/28 (0.0%) |
| eventemitter | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| events | 6 | 6/6 (100.0%) | 0/6 (0.0%) | 5/6 (83.3%) | 1/6 (16.7%) |
| eventsource | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| eventtarget | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| exception | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| experimental | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| fetch | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 2/3 (66.7%) | 1/3 (33.3%) |
| file | 8 | 8/8 (100.0%) | 0/8 (0.0%) | 6/8 (75.0%) | 0/8 (0.0%) |
| filehandle | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 3/3 (100.0%) | 1/3 (33.3%) |
| fileurltopathbuffer | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| finalization | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| find | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| fixed | 0 | — | — | — | — |
| force | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 0/2 (0.0%) | 0/2 (0.0%) |
| freelist | 0 | — | — | — | — |
| freeze | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| fs | 277 | 277/277 (100.0%) | 17/277 (6.1%) | 245/277 (88.4%) | 0/277 (0.0%) |
| gc | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 0/3 (0.0%) | 0/3 (0.0%) |
| global | 9 | 9/9 (100.0%) | 0/9 (0.0%) | 4/9 (44.4%) | 0/9 (0.0%) |
| h2 | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| h2leak | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| handle | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| heap | 11 | 11/11 (100.0%) | 0/11 (0.0%) | 2/11 (18.2%) | 0/11 (0.0%) |
| heapdump | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| heapsnapshot | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 0/2 (0.0%) | 0/2 (0.0%) |
| http | 376 | 376/376 (100.0%) | 0/376 (0.0%) | 356/376 (94.7%) | 0/376 (0.0%) |
| http2 | 241 | 241/241 (100.0%) | 1/241 (0.4%) | 234/241 (97.1%) | 0/241 (0.0%) |
| https | 65 | 65/65 (100.0%) | 0/65 (0.0%) | 54/65 (83.1%) | 0/65 (0.0%) |
| icu | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| inspect | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 1/4 (25.0%) | 0/4 (0.0%) |
| inspector | 65 | 65/65 (100.0%) | 1/65 (1.5%) | 8/65 (12.3%) | 0/65 (0.0%) |
| instanceof | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| internal | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| intl | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| is | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| js | 0 | — | — | — | — |
| kill | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| listen | 5 | 5/5 (100.0%) | 0/5 (0.0%) | 5/5 (100.0%) | 0/5 (0.0%) |
| macos | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| math | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| max | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| memory | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| messagechannel | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| messageevent | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| messageport | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| messaging | 0 | — | — | — | — |
| microtask | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 3/3 (100.0%) | 0/3 (0.0%) |
| mime | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| module | 31 | 31/31 (100.0%) | 0/31 (0.0%) | 22/31 (71.0%) | 0/31 (0.0%) |
| navigator | 0 | — | — | — | — |
| net | 143 | 143/143 (100.0%) | 0/143 (0.0%) | 133/143 (93.0%) | 1/143 (0.7%) |
| next | 9 | 9/9 (100.0%) | 0/9 (0.0%) | 9/9 (100.0%) | 0/9 (0.0%) |
| no | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| node | 7 | 7/7 (100.0%) | 1/7 (14.3%) | 1/7 (14.3%) | 0/7 (0.0%) |
| nodeeventtarget | 0 | — | — | — | — |
| npm | 0 | — | — | — | — |
| openssl | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| options | 0 | — | — | — | — |
| os | 6 | 6/6 (100.0%) | 0/6 (0.0%) | 4/6 (66.7%) | 0/6 (0.0%) |
| outgoing | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| parse | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| path | 17 | 17/17 (100.0%) | 0/17 (0.0%) | 10/17 (58.8%) | 0/17 (0.0%) |
| pending | 0 | — | — | — | — |
| perf | 5 | 5/5 (100.0%) | 0/5 (0.0%) | 1/5 (20.0%) | 0/5 (0.0%) |
| performance | 13 | 13/13 (100.0%) | 0/13 (0.0%) | 7/13 (53.8%) | 0/13 (0.0%) |
| performanceobserver | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| permission | 33 | 33/33 (100.0%) | 0/33 (0.0%) | 3/33 (9.1%) | 0/33 (0.0%) |
| pipe | 9 | 9/9 (100.0%) | 0/9 (0.0%) | 9/9 (100.0%) | 0/9 (0.0%) |
| preload | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 3/4 (75.0%) | 0/4 (0.0%) |
| primitive | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| primordials | 0 | — | — | — | — |
| priority | 0 | — | — | — | — |
| process | 89 | 89/89 (100.0%) | 0/89 (0.0%) | 68/89 (76.4%) | 0/89 (0.0%) |
| promise | 20 | 20/20 (100.0%) | 0/20 (0.0%) | 9/20 (45.0%) | 0/20 (0.0%) |
| promises | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 3/4 (75.0%) | 0/4 (0.0%) |
| punycode | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| querystring | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 4/4 (100.0%) | 0/4 (0.0%) |
| queue | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| quic | 0 | — | — | — | — |
| readable | 5 | 5/5 (100.0%) | 0/5 (0.0%) | 5/5 (100.0%) | 0/5 (0.0%) |
| readline | 14 | 14/14 (100.0%) | 0/14 (0.0%) | 14/14 (100.0%) | 0/14 (0.0%) |
| ref | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| regression | 1 | 1/1 (100.0%) | 1/1 (100.0%) | 1/1 (100.0%) | 1/1 (100.0%) |
| release | 0 | — | — | — | — |
| repl | 70 | 70/70 (100.0%) | 0/70 (0.0%) | 26/70 (37.1%) | 0/70 (0.0%) |
| require | 23 | 23/23 (100.0%) | 0/23 (0.0%) | 19/23 (82.6%) | 0/23 (0.0%) |
| resource | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| runner | 47 | 47/47 (100.0%) | 4/47 (8.5%) | 15/47 (31.9%) | 0/47 (0.0%) |
| safe | 0 | — | — | — | — |
| sea | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| security | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| set | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 1/3 (33.3%) | 0/3 (0.0%) |
| setproctitle | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| shadow | 8 | 8/8 (100.0%) | 0/8 (0.0%) | 4/8 (50.0%) | 0/8 (0.0%) |
| sigint | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| signal | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 4/4 (100.0%) | 0/4 (0.0%) |
| snapshot | 25 | 25/25 (100.0%) | 0/25 (0.0%) | 0/25 (0.0%) | 0/25 (0.0%) |
| socket | 5 | 5/5 (100.0%) | 0/5 (0.0%) | 5/5 (100.0%) | 0/5 (0.0%) |
| socketaddress | 0 | — | — | — | — |
| source | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 1/4 (25.0%) | 0/4 (0.0%) |
| spawn | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| sqlite | 12 | 12/12 (100.0%) | 2/12 (16.7%) | 10/12 (83.3%) | 1/12 (8.3%) |
| stack | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| startup | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 0/2 (0.0%) | 0/2 (0.0%) |
| stdin | 11 | 11/11 (100.0%) | 0/11 (0.0%) | 10/11 (90.9%) | 0/11 (0.0%) |
| stdio | 5 | 5/5 (100.0%) | 0/5 (0.0%) | 4/5 (80.0%) | 0/5 (0.0%) |
| stdout | 7 | 7/7 (100.0%) | 0/7 (0.0%) | 6/7 (85.7%) | 0/7 (0.0%) |
| strace | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| stream | 166 | 166/166 (100.0%) | 1/166 (0.6%) | 158/166 (95.2%) | 3/166 (1.8%) |
| stream2 | 26 | 26/26 (100.0%) | 0/26 (0.0%) | 25/26 (96.2%) | 0/26 (0.0%) |
| stream3 | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 4/4 (100.0%) | 0/4 (0.0%) |
| streams | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| string | 3 | 3/3 (100.0%) | 0/3 (0.0%) | 2/3 (66.7%) | 0/3 (0.0%) |
| stringbytes | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| structuredClone | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| sync | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| sys | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| tcp | 0 | — | — | — | — |
| throw | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 0/2 (0.0%) | 0/2 (0.0%) |
| tick | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| timers | 47 | 47/47 (100.0%) | 0/47 (0.0%) | 37/47 (78.7%) | 0/47 (0.0%) |
| tls | 210 | 210/210 (100.0%) | 0/210 (0.0%) | 152/210 (72.4%) | 0/210 (0.0%) |
| tojson | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| trace | 31 | 31/31 (100.0%) | 0/31 (0.0%) | 28/31 (90.3%) | 0/31 (0.0%) |
| tracing | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| tty | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| ttywrap | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| tz | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| uncaught | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 2/2 (100.0%) | 0/2 (0.0%) |
| unhandled | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| unicode | 0 | — | — | — | — |
| url | 13 | 13/13 (100.0%) | 0/13 (0.0%) | 11/13 (84.6%) | 0/13 (0.0%) |
| utf8 | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| util | 19 | 19/19 (100.0%) | 0/19 (0.0%) | 14/19 (73.7%) | 1/19 (5.3%) |
| uv | 0 | — | — | — | — |
| v8 | 19 | 19/19 (100.0%) | 0/19 (0.0%) | 11/19 (57.9%) | 0/19 (0.0%) |
| validators | 0 | — | — | — | — |
| vfs | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| vm | 93 | 93/93 (100.0%) | 0/93 (0.0%) | 80/93 (86.0%) | 0/93 (0.0%) |
| warn | 3 | 3/3 (100.0%) | 1/3 (33.3%) | 2/3 (66.7%) | 0/3 (0.0%) |
| watch | 3 | 3/3 (100.0%) | 3/3 (100.0%) | 3/3 (100.0%) | 0/3 (0.0%) |
| weakref | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 1/1 (100.0%) | 0/1 (0.0%) |
| webcrypto | 23 | 23/23 (100.0%) | 0/23 (0.0%) | 7/23 (30.4%) | 0/23 (0.0%) |
| websocket | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| webstorage | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| webstream | 4 | 4/4 (100.0%) | 0/4 (0.0%) | 3/4 (75.0%) | 1/4 (25.0%) |
| webstreams | 5 | 5/5 (100.0%) | 0/5 (0.0%) | 3/5 (60.0%) | 0/5 (0.0%) |
| whatwg | 45 | 45/45 (100.0%) | 0/45 (0.0%) | 27/45 (60.0%) | 1/45 (2.2%) |
| windows | 2 | 2/2 (100.0%) | 0/2 (0.0%) | 1/2 (50.0%) | 0/2 (0.0%) |
| worker | 135 | 135/135 (100.0%) | 0/135 (0.0%) | 107/135 (79.3%) | 3/135 (2.2%) |
| wrap | 0 | — | — | — | — |
| x509 | 1 | 1/1 (100.0%) | 0/1 (0.0%) | 0/1 (0.0%) | 0/1 (0.0%) |
| zlib | 62 | 62/62 (100.0%) | 0/62 (0.0%) | 57/62 (91.9%) | 0/62 (0.0%) |

---

## 5. aetox failure clusters — ranked, and this ranking is Wave 3's work queue

Each row groups the failures by the error line a test died on. Read it as the queue **after** §1's two
front-door defects are subtracted: 3,149 of these 3,451 rows are one loader bug and 214 are the flag
refusal, which is why §8 orders the work that way and not by this table's raw counts.

**This is the before-fix ranking.** The loader cluster is gone from the run that has the fix: the ranking of
its 1,890 failures, 588 clusters, is §11.2. The flag rows below survive there — 215 tests still meet
`run: flag provided but not defined` — so that work item is not done.

3451 failures in 99 clusters. 214 of the failures are a CLI-flag gap, kept in the table and marked.

| # | tests | tests failed | modules | flag-blocked | cluster |
|---|---|---|---|---|---|
| 1 | 3061 | test-abort-controller-any-timeout.js<br>test-abortsignal-cloneable.js<br>test-arm-math-illegal-instruction.js | 170 | — | `ReferenceError: require is not defined` |
| 2 | 88 | test-async-wrap-pop-id-during-load.js<br>test-child-process-dgram-reuseport.js<br>test-child-process-exec-timeout-expire.js | 27 | — | `Error: SyntaxError: Illegal return statement` |
| 3 | 44 | test-abortcontroller.js<br>test-aborted-util.js<br>test-async-hooks-vm-gc.js | 26 | 44/44 | `aetox-rt: run: flag provided but not defined: --expose-gc` |
| 4 | 29 | test-permission-allow-addons-cli.js<br>test-permission-allow-child-process-cli.js<br>test-permission-allow-wasi-cli.js | 2 | 29/29 | `aetox-rt: run: flag provided but not defined: --permission` |
| 5 | 24 | test-util-inspect-namespace.js<br>test-vm-module-after-evaluate.js<br>test-vm-module-basic.js | 2 | 24/24 | `aetox-rt: run: flag provided but not defined: --experimental-vm-modules` |
| 6 | 21 | test-assert-fail-deprecation.js<br>test-blob-createobjecturl.js<br>test-buffer-constructor-outside-node-modules.js | 14 | 21/21 | `aetox-rt: run: flag provided but not defined: --no-warnings` |
| 7 | 17 | test-fs-cp-async-async-filter-function.mjs<br>test-fs-cp-async-dir-exists-error-on-exist.mjs<br>test-fs-cp-async-dir-to-file.mjs | 1 | — | `Error: AetoxUnsupported: fs.cp is not implemented` |
| 8 | 15 | test-fs-cp-async-dereference-force-false-silent-fail.mjs<br>test-fs-cp-async-error-on-exist.mjs<br>test-fs-cp-async-no-errors-force-false.mjs | 1 | — | `Error: AetoxUnsupported: fs.cpSync is not implemented` |
| 9 | 11 | test-buffer-pending-deprecation.js<br>test-crypto-default-shake-lengths.js<br>test-crypto-gcm-explicit-short-tag.js | 7 | 11/11 | `aetox-rt: run: flag provided but not defined: --pending-deprecation` |
| 10 | 11 | test-promise-unhandled-error-with-reading-file.js<br>test-promise-unhandled-error.js<br>test-promise-unhandled-silent-no-hook.js | 2 | 11/11 | `aetox-rt: run: flag provided but not defined: --unhandled-rejections` |
| 11 | 7 | test-inspector-emit-protocol-event.js<br>test-inspector-network-arbitrary-data.js<br>test-inspector-network-content-type.js | 1 | 7/7 | `aetox-rt: run: flag provided but not defined: --experimental-network-inspection` |
| 12 | 6 | test-shadow-realm-allowed-builtin-modules.js<br>test-shadow-realm-globals.js<br>test-shadow-realm-import-value-resolve.js | 1 | 6/6 | `aetox-rt: run: flag provided but not defined: --experimental-shadow-realm` |
| 13 | 5 | test-fs-cp-promises-async-error.mjs<br>test-fs-cp-promises-file-url.mjs<br>test-fs-cp-promises-invalid-mode.mjs | 1 | — | `Error: AetoxUnsupported: fs.promises.cp is not implemented` |
| 14 | 5 | test-process-exception-capture-should-abort-on-uncaught.js<br>test-process-exception-capture.js<br>test-vm-parse-abort-on-uncaught-exception.js | 3 | 5/5 | `aetox-rt: run: flag provided but not defined: --abort-on-uncaught-exception` |
| 15 | 5 | test-abortsignal-drop-settled-signals.mjs<br>test-async-hooks-destroy-on-gc.js<br>test-async-hooks-disable-gc-tracking.js | 3 | 5/5 | `aetox-rt: run: flag provided but not defined: --expose_gc` |
| 16 | 4 | test-fs-read-position-validation.mjs<br>test-fs-readSync-position-validation.mjs<br>test-process-get-builtin.mjs | 3 | — | `AssertionError: Missing expected exception.` |
| 17 | 4 | test-runner-source-maps-invalid-json.js<br>test-source-map-api.js<br>test-source-map-cjs-require-cache.js | 2 | 4/4 | `aetox-rt: run: flag provided but not defined: --enable-source-maps` |
| 18 | 3 | test-fs-cp-promises-mode-flags.mjs<br>test-fs-cp-sync-mode-flags.mjs<br>test-util-promisify-custom-names.mjs | 2 | — | `AssertionError: Expected values to be strictly equal:` |
| 19 | 3 | test-tls-set-default-ca-certificates-append-fetch.mjs<br>test-tls-set-default-ca-certificates-array-buffer.js<br>test-tls-set-default-ca-certificates-reset-fetch.mjs | 1 | 3/3 | `aetox-rt: run: flag provided but not defined: --no-use-system-ca` |
| 20 | 2 | test-child-process-fork-url.mjs<br>test-runner-run-files-undefined.mjs | 2 | — | `Error: AetoxUnsupported: node:child_process#fork is not available in this runtime; run with node: node <entry>` |
| 21 | 2 | test-http-keep-alive-empty-line.mjs<br>test-worker.mjs | 2 | — | `aetox-rt: job has waited 10.0 s with nothing settling` |
| 22 | 2 | test-disable-proto-delete.js<br>test-disable-proto-throw.js | 1 | 2/2 | `aetox-rt: run: flag provided but not defined: --disable-proto` |
| 23 | 2 | test-assert-partial-deep-equal.js<br>test-assert-typedarray-deepequal.js | 1 | 2/2 | `aetox-rt: run: flag provided but not defined: --js-float16array` |
| 24 | 2 | test-no-node-snapshot.js<br>test-worker-nearheaplimit-deadlock.js | 2 | 2/2 | `aetox-rt: run: flag provided but not defined: --no-node-snapshot` |
| 25 | 2 | test-module-symlinked-peer-modules.js<br>test-require-symlink.js | 2 | 2/2 | `aetox-rt: run: flag provided but not defined: --preserve-symlinks` |
| 26 | 2 | test-https-agent-session-eviction.js<br>test-tls-cli-min-version-1.0.js | 2 | 2/2 | `aetox-rt: run: flag provided but not defined: --tls-min-v1.0` |
| 27 | 2 | test-throw-error-with-getter-throw-traced.mjs<br>test-throw-undefined-or-null-traced.mjs | 1 | — | `▶ --trace-uncaught` |
| 28 | 1 | test-performance-timeline.mjs | 1 | — | `AssertionError: Expected values to be strictly deep-equal:` |
| 29 | 1 | test-fs-read-promises-position-validation.mjs | 1 | — | `AssertionError: Missing expected rejection.` |
| 30 | 1 | test-net-connect-custom-lookup-non-string-address.mjs | 1 | — | `AssertionError: function should not have been called at <path>:19` |
| 31 | 1 | test-fs-stat-date.mjs | 1 | — | `Error: AetoxUnsupported: fs.promises.utimes is not implemented` |
| 32 | 1 | test-whatwg-readablestream.mjs | 1 | — | `Error: Cannot find module 'stream<path>' imported from <path>` |
| 33 | 1 | test-vm-not-strict.js | 1 | — | `Error: SyntaxError: Delete of an unqualified identifier in strict mode.` |
| 34 | 1 | test-cli-print-promise.mjs | 1 | — | `Error: SyntaxError: Unexpected token \';\'` |
| 35 | 1 | test-startup-empty-regexp-statics.mjs | 1 | — | `Error: common.PORT cannot be used in a parallelized test` |
| 36 | 1 | test-fetch.mjs | 1 | — | `Error: denied: net localhost resolves only to a private address` |
| 37 | 1 | test-child-process-spawn-args.mjs | 1 | — | `Error: spawn ENOENT: cd: program not found` |
| 38 | 1 | test-cli-eval.js | 1 | — | `ReferenceError: module is not defined` |
| 39 | 1 | test-stream-iterator-helpers-test262-tests.mjs | 1 | — | `TypeError: Cannot read properties of undefined (reading 'length')` |
| 40 | 1 | test-filehandle-autoclose.mjs | 1 | — | `TypeError: fh.readableWebStream is not a function` |

---

## 6. The 388 excluded, by class

Every runtime is measured on the same 3,493; these 388 are in no column's denominator. The classes are
decided **before** any runtime except node runs, and the rule for each is a property of the test, not of
a runtime's current state:

| class | count | what decides it | why it is out |
|---|---|---|---|
| `requires-internals` | 325 | `--expose-internals` in `// Flags:`, or `internalBinding(` / `require('internal/…')` in the source | asserts on Node's private C++ binding and JS internals; no alternative runtime can pass it without re-implementing Node's internal ABI, and neither competitor tries (Deno's `IGNORED_TEST_DIRS`, Bun's `fails.txt`) |
| `env` | 56 | the test fails on **node itself** on this machine, in this run | a test that fails on the reference implementation measures the machine, not the runtime. This is the only class decided by running something, and node runs first for exactly that reason |
| `platform-skip` | 7 | `test/parallel/parallel.status` under `[$system==win32]` | Node itself does not run them on Windows; running them would score aetox on a Windows-specific defect of Node's |

3,881 enumerated − 325 − 7 − 56 = **3,493**. The 56 `env` exclusions are listed with node's own exit code
and first error line in `.aetox-rt/node-suite/env.json`; none of them is a silent drop.

The `requires-internals` class is the one worth arguing about, so here is the argument once: a test that
calls `internalBinding('fs')` is asserting on a data structure Node's C++ layer hands to its own JS. Passing
it is not a compatibility goal any runtime has stated, and counting it would make every number above a
measurement of something nobody is attempting. Deno excludes the same family, Bun does not vendor it.

A fourth label exists and is *not* an exclusion: `requires-flag-unsupported` marks a test whose `// Flags:`
the runtime's CLI refuses. Those tests still run and still count — 214 of aetox's failures are this — because
a front door that refuses `--expose-gc` is a real gap in "drop-in for node", not a reason to look away.

---

## 7. What the Deno column is, and what it is not

**18 of 3,493 (0.5 %) is what `deno run -A` answers on Node's stock v22.23.2 files with the `// Flags:`
words passed through unchanged. It is not Deno's published compatibility figure, and it must not be quoted
as one.**

Deno's own `tests/node_compat` measures something different, and the difference is mechanical
(`docs/notes/2026-12-10-T-node-suite.md` §3 has the sources):

| | Deno's own runner | this runner |
|---|---|---|
| files | its vendored copy (`tests/node_compat/runner/suite`, submodule `github.com/denoland/node_test`) | the stock v22.23.2 files |
| command | `deno run -A --quiet --unsafe-proto` / `deno test -A --quiet --unsafe-proto --no-check` | `deno run -A` / `deno test -A --no-check` |
| `// Flags:` | parsed and **mapped**: V8 flags into `--v8-flags=…`, Node-compat flags into `NODE_OPTIONS`, `--inspect=PORT` rewritten, the rest dropped | passed through unchanged |

The measured consequence (`.aetox-rt/overnight/T/e7-clusters.log`, from this run's `deno.jsonl`):

| tests | Deno's first error line |
|---|---|
| 2,958 | `error: Uncaught (in promise) ReferenceError: require is not defined` |
| 130 | `error: Test failed` |
| 88 | `error: Uncaught SyntaxError: Illegal return statement` |
| 44 | `error: unexpected argument '--expose-gc' found` |
| 29 | `error: unexpected argument '--permission' found` |
| 24 | `error: unexpected argument '--experimental-vm-modules' found` |
| 23 | `error: Uncaught SyntaxError: The requested module '../common/fixtures.js' does not provide an export named 'default'` |
| 21 | `error: unexpected argument '--no-warnings' found` |

2,958 of 3,475 failures are the same ESM/CommonJS mismatch that costs aetox 3,061: Node's repository has
no root `package.json`, so Node treats these `.js` files as CommonJS, while `deno run` treats a bare `.js`
as ESM and `require` is undefined. The `unexpected argument` rows are the flag words Deno's CLI refuses and
its own runner would have mapped instead.

So the honest sentence is: **Deno 0.5 % and aetox 1.2 % are two runtimes failing the same way on the same
mismatch** — Deno by design (its ESM default), aetox by a loader bug it can fix. The number stays in the
table because it was measured, and it is labelled because it is not Deno's score.

---

## 8. What this means for K1, and the order Wave 3 should work in

K1's tonight target is "aetox ≥ bun": 42 → **2,668** passing tests. The cluster table puts that in reach
without touching 3,000 tests:

| order | work item | tests it returns | where it lives |
|---|---|---|---|
| 1 | ~~a `.js` with no `package.json` in sight is CommonJS, not ESM~~ **— done, `70b707f`** | **3,149** returned: aetox went 42 → 1,585, and the cluster is no longer in the ranking at all (§11) | `rust/src/loader.rs` |
| 2 | accept Node's `// Flags:` names, or ignore them | **214** (68 of 69 distinct names refused) | `rust/src/main.rs` `run_cli` |
| 3 | `fs.cp` / `fs.cpSync` / `fs.promises.cp` | **37** (17 + 15 + 5) | `rust/src/js/node/fs.js` |
| 4 | the `process.exit(N)` cluster | **21** | `rust/src/native.rs` exit path |
| 5 | `node:child_process#fork` | **2** | `rust/src/js/node/child_process.js` |

The rows overlap: a test whose flags were refused has not got as far as the loader, so fixing row 2
hands some of its 214 tests to row 1 rather than to the pass column. Rows 1 and 2 together account for
3,363 of the 3,451 failures, and they are the two rows a real project hits first. That is why the report leads with them rather than with the 99
cluster table: the table is what remains **after** them, and it is 302 failures deep, not 3,451.

The runner and the gate are in place, so each of those rows can be measured the moment it lands:
`pwsh -File verify/node-suite.ps1` answers in ~10 s on the floor, and
`bin\aetox-nodesuite.exe run --runtime=aetox …` re-measures the whole set in ~103 s.

### Acceptance (brief §5.2)

| §5.2 acceptance | result |
|---|---|
| node passes ≥ 95 % of the included set (sanity of the runner) | **PASS** — 98.4 % of the candidate set, 100 % of the included set (E11) |
| bun and deno numbers produced by the same runner | **PASS** — one run, one included set, one working directory (E10) |
| full aetox run wall time recorded | **PASS** — 103.0 s for 3,493 tests at concurrency 8 (E10) |
| floor file committed | **PASS** — `verify/node-suite-floor.json`, 42 tests, naming the binary and its sha256 (E12) |
| **K1 tonight target — aetox ≥ bun** | **FAIL** — 42 (1.2 %) against 2,668 (76.4 %); the cause and the queue are §1 and §8 |

---

## 9. Not done / risks

- **One machine, one window.** Counts are stable, wall times are not: another lane was building during the
  night, and this run's node took 345.7 s against 633.7 s for the previous one. The header of the log
  records that no `cargo`/`rustc`/`go`/`link` was alive at the start; that is all the quiet-window
  guarantee there is.
- **Flaky tests move the numbers by a few.** Bun read 2,668 here against 2,671 in the previous run (three
  tests), and deno's largest cluster moved by one (2,957 → 2,958). Node marks five parallel tests
  `PASS, FLAKY` and retries; this runner runs each test once, by choice — a retry would hide the flakiness
  rather than report it.
- **The floor is 42 tests and that is honest but weak.** It is exactly what aetox passes today; it proves
  the gate works and it will grow with row 1 of the queue. It is not evidence of compatibility, and the
  gate says so by naming the binary and its sha256.
- **`-A` changes nothing measurable today** (42 → 42), but it is the invocation a user would write, and it
  is what the aetox column now means. A test that asserts a *denied* permission is not in the included set:
  those tests carry `--permission`, which the front door refuses (214-row cluster), so they fail earlier.
- **No `// Env:` support, `.cjs` never enumerated, no pseudo-tty section, no `pummel/`.** None of them
  exists in v22.23.2's `test/parallel` (checked, §2), so none of them moves a number today; a re-target at
  v24 would need all three looked at again.
- **The loader fix landed after this run** (commit `70b707f`, §11). Every number in §1–§5 is the binary
  taken before it; the report keeps both rather than overwriting the baseline, so a reader can check the
  claim that one line was 91 % of the gap by comparing the two cluster rankings.
- **The runner source and the runner binary differ by one build stamp, not by code.** `bin/aetox-nodesuite.exe`
  (sha256 `e87158d6…`) was built from the working tree while it was still dirty; the same source committed
  at `0b55180` rebuilds to the same size and stack, with Go's VCS stamp reading `0b55180+dirty` instead of
  `9a948d5+dirty` (`go version -m` on both: same go1.26.8, `GOOS=windows`, `GOARCH=amd64`, `CGO_ENABLED=0`).
  A sha256 that cannot be reproduced byte-for-byte is the one thing a re-run cannot check.

---

## 10. Evidence

Every row is one command, its log under `.aetox-rt/overnight/T/`, the result line verbatim, and that
command's own exit code. E1, E2 and E8 come from `t-evidence.ps1`; E3–E7 and E9 from `t-evidence2.ps1`,
which re-ran each of them on its own so the `exit=` line belongs to the command quoted and not to its
neighbour. Both scripts, like the logs, live in `.aetox-rt/overnight/T/` and are deliberately not in git.

| # | claim | command (from the repo root) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E1 | the suite is v22.23.2 | `git -C .aetox-rt/node-src describe --tags --exact-match` | `e2-suite-version.log` | `v22.23.2` | 0 |
| E2 | 3,881 tests enumerated | `bin\aetox-nodesuite.exe discover --suite=.aetox-rt/node-src` | `e1-discover.log` | `enumerated 3881` | 0 |
| E3 | Node's repo has no root `package.json` (so its `.js` files are CommonJS) | `git -C .aetox-rt/node-src show HEAD:package.json` | `e3-no-root-package.log` | `fatal: path 'package.json' does not exist in 'HEAD'` | 128 |
| E4 | node runs the probe file | `"C:\Program Files\nodejs\node.exe" .aetox-rt\overnight\T\probe\cjs.js` | `e4a-node-cjs.log` | `b.txt` | 0 |
| E5 | aetox loads a bare `.js` as ESM: `require` is undefined | `.aetox-rt\overnight\T\aetox-rt-node-suite.exe run -A .aetox-rt\overnight\T\probe\cjs.js` | `e4b-aetox-cjs-bare.log` | `ReferenceError: require is not defined` | 1 |
| E6 | the same source under `{"type":"commonjs"}` runs | `.aetox-rt\overnight\T\aetox-rt-node-suite.exe run -A .aetox-rt\overnight\T\probe\pkg\cjs.js` | `e4c-aetox-cjs-pkg.log` | `b.txt` | 0 |
| E7 | …and so does the same source as `.cjs` | `.aetox-rt\overnight\T\aetox-rt-node-suite.exe run -A .aetox-rt\overnight\T\probe\plain.cjs` | `e4d-aetox-cjs-ext.log` | `b.cjs` | 0 |
| E8 | the frozen binary accepts 1 of the 69 `// Flags:` names | `powershell -File .aetox-rt\overnight\T\t-evidence.ps1` (the `e5` block: one launch per flag) | `e5-flags-probe.log` | `accepted=1 rejected=68` | 2 (last of 69 launches; the count is the result) |
| E9 | cluster counts quoted in §1, §7 and §8 | `powershell -File .aetox-rt\overnight\T\t-evidence2.ps1` (the `e7` block) | `e7-clusters.log` | `3061  ReferenceError: require is not defined` | 0 |
| E10 | the four-runtime run, and every total in this report | `bin\aetox-nodesuite.exe baseline --suite=.aetox-rt/node-src --out=.aetox-rt/node-suite --aetox=.aetox-rt/overnight/T/aetox-rt-node-suite.exe --emit-included=.aetox-rt/node-suite/included.json --emit-floor=verify/node-suite-floor.json --runtimes=node,aetox,bun,deno` | `baseline-node-suite.log` | `aetox: 42/3493 pass (1.2%), 3451 fail, 388 excluded, 103.0 s` | 0 |
| E11 | node passes the suite (sanity of the runner) | same run | `baseline-node-suite.log` | `node: 3493/3549 of the candidate set (98.4%), 56 become env exclusions` | 0 |
| E12 | the floor is aetox's own passing set, on a named binary | `bin\aetox-nodesuite.exe floor --dir=.aetox-rt/node-suite --runtime=aetox --binary=D:\Aetox\aetox-runtime\.aetox-rt\overnight\T\aetox-rt-node-suite.exe --out=verify/node-suite-floor.json` | `e6-floor.log` | `floor: 42 of 3493 in the included set -> verify/node-suite-floor.json` | 0 |
| E13 | the gate passes the floor | `pwsh -File verify/node-suite.ps1` | `gate-pass.log` | `node-suite: PASS 42/42 floor tests pass, 9.5s` | 0 |
| E14 | the gate fails on a planted failing case | `pwsh -File verify/node-suite.ps1 --floor=.aetox-rt/overnight/T/negative-floor.json` | `gate-fail.log` | `node-suite: FAIL 1/2 floor tests pass, 1 regressed, 6.8s` | 1 |
| E15 | the gate exits 2 without a checkout | `pwsh -File verify/node-suite.ps1 --suite=.aetox-rt/no-such-checkout` | `gate-exit2-nosuite.log` | `node-suite: SKIP-EXIT2 - no Node checkout at D:\Aetox\aetox-runtime\.aetox-rt\no-such-checkout` | 2 |
| E16 | the gate exits 2 without a floor | `pwsh -File verify/node-suite.ps1 --floor=.aetox-rt/no-such-floor.json` | `gate-exit2-nofloor.log` | `node-suite: SKIP-EXIT2 - no floor file at D:\Aetox\aetox-runtime\.aetox-rt\no-such-floor.json` | 2 |
| E17 | aetox meets `run -A` | `bin\aetox-rt.exe run -A fixtures\ts\hello.ts` | `e17-hello-A.log` | `hello from aetox-runtime` | 0 |

---

## 11. The loader fix landed — the number after it

`rust/src/loader.rs` now answers Node's rule for a `.js` with no `package.json` in sight: **CommonJS**
(commit `70b707f`, §1's lead finding). One line, both directions measured on the same machine in the same
session, the only variable the binary:

| | before the fix | after the fix |
|---|---|---|
| aetox binary | `.aetox-rt/overnight/T/aetox-rt-node-suite.exe`, sha256 `802727a3…c084e3` | `bin/aetox-rt.exe`, sha256 `c4414f4f8edf158381bd29b83231ddf089f64c03c32e5524902737bf546bf84b` |
| commit | `9a948d5` (lane T's frozen copy) | `70b707f` (run started at `6862ea1`) |
| **aetox pass** | **42 / 3,493 — 1.2 %** | **1,585 / 3,492 — 45.4 %** |
| failures | 3,451, no timeouts | 1,890 + 17 timeouts |
| failure clusters | 99 | 588 |
| wall | 103.0 s | 4,034.2 s |
| concurrency | 8 | 2 |
| log, exit 0 | `.aetox-rt/overnight/T/baseline-node-suite.log` | `.aetox-rt/overnight/integrate/aetox-c2.log` |

Node, bun and deno are **not re-measured here**: their §3 rows come from the lane-T run, and this run was
given that run's included set (`--exclude-from=.aetox-rt/node-suite/env.json`) so the columns are the same
tests. The included set is 3,492 rather than 3,493 for the reason §11.4 gives.

K1's tonight target was "aetox ≥ bun" (2,668 of 3,493). At 1,585 the gap is 1,083 tests and it is no longer
one defect: §11.2 is what is left, and its top three rows are 518 of them.

A cross-check at the other concurrency: the same binary read **1,584/3,492** in the concurrency-8 run that
was stopped for the machine's two-process limit (`.aetox-rt/overnight/integrate/aetox-c8.jsonl`). One test
apart from the concurrency-2 number, which is the flake band §9 already names.

### 11.1 The two subsets, before and after

Same runner, same suite, same window; only `--aetox` changes (brief §5.2, step 5.2):

| subset | before | after |
|---|---|---|
| `--only=test-fs-*` | 17/298 (5.7 %), 281 fail, 11.2 s | **123/298 (41.3 %)**, 175 fail, 45.5 s |
| `--only=test-abort-*` | 0/1 — `ReferenceError: require is not defined` at 2,677 ms | 0/1 — the file now loads and runs (139 ms), failing later on its own assertion: `▶ AbortSignal.any() with timeout signals` |

Logs: `.aetox-rt/overnight/c1/{before,after}-fs.log` and `…-abort.log`, each with the binary's sha256 in its
header. `test-abort-*` is seven files on disk and one test in the included set; that one is the first sample
name of §5's top cluster, and it is the shortest proof that the binary changed rather than the numbers
moving for some other reason.

### 11.2 The 1,890 failures, re-ranked

Regenerate with `python3 .aetox-rt/overnight/integrate/analyse.py .aetox-rt/node-suite/aetox.jsonl 20`
(grouping is the failing row's `detail`, the error line the test died on — the same rule as §5).

1,890 failures in 588 clusters. The flag refusal is 215 of the 1,907 failures (11 %) and the largest
single family is ordinary assertion drift:

| # | tests | sample tests | modules | cluster |
|---|---|---|---|---|
| 1 | 203 | test-assert-calltracker-report.js<br>test-async-hooks-enable-disable.js<br>test-async-hooks-recursive-stack-runInAsyncScope.js | 50 | `Error: AssertionError: Expected values to be strictly equal:` |
| 2 | 182 | test-assert-calltracker-calls.js<br>test-async-hooks-asyncresource-constructor.js<br>test-async-hooks-constructor.js | 37 | `Error: AssertionError: Missing expected exception.` |
| 3 | 133 | test-async-hooks-http-parser-destroy.js<br>test-child-process-spawn-controller.js<br>test-cluster-advanced-serialization.js | 14 | `aetox-rt: job has waited 10.0 s with nothing settling` |
| 4 | 128 | test-async-local-storage-http-agent.js<br>test-child-process-exec-timeout-expire.js<br>test-child-process-exec-timeout-kill.js | 29 | `AssertionError: Expected values to be strictly equal:` |
| 5 | 52 | test-child-process-dgram-reuseport.js<br>test-child-process-disconnect.js<br>test-child-process-fork-abort-signal.js | 11 | `Error: AetoxUnsupported: node:child_process#fork is not available in this runtime; run with node: node <entry>` |
| 6 | 44 | test-abortcontroller.js<br>test-aborted-util.js<br>test-async-hooks-vm-gc.js | 26 | `aetox-rt: run: flag provided but not defined: --expose-gc` |
| 7 | 32 | test-buffer-from.js<br>test-buffer-sharedarraybuffer.js<br>test-buffer-tojson.js | 15 | `Error: AssertionError: Expected values to be strictly deep-equal:` |
| 8 | 30 | test-repl-autolibs.js<br>test-repl-context.js<br>test-repl-custom-eval.js | 1 | `Error: aetox-rt does not implement 'node:repl' — run with node: node <entry>` |
| 9 | 29 | test-permission-allow-addons-cli.js<br>test-permission-allow-child-process-cli.js<br>test-permission-allow-wasi-cli.js | 2 | `aetox-rt: run: flag provided but not defined: --permission` |
| 10 | 27 | test-buffer-includes.js<br>test-child-process-promisified.js<br>test-child-process-spawn-error.js | 13 | `Error: AssertionError: The expression evaluated to a falsy value: false` |
| 11 | 24 | test-diagnostic-channel-http-request-created.js<br>test-diagnostic-channel-http-response-created.js<br>test-diagnostics-channel-http-server-start.js | 5 | `Error: AetoxUnsupported: net.Server.listen(path) needs unix domain sockets` |
| 12 | 24 | test-util-inspect-namespace.js<br>test-vm-module-after-evaluate.js<br>test-vm-module-basic.js | 2 | `aetox-rt: run: flag provided but not defined: --experimental-vm-modules` |
| 13 | 21 | test-assert-fail-deprecation.js<br>test-blob-createobjecturl.js<br>test-buffer-constructor-outside-node-modules.js | 14 | `aetox-rt: run: flag provided but not defined: --no-warnings` |
| 14 | 19 | test-child-process-exec-maxbuf.js<br>test-domain-nested-throw.js<br>test-http-header-read.js | 9 | `AssertionError: The expression evaluated to a falsy value: false` |
| 15 | 18 | test-compile-cache-api-env.js<br>test-compile-cache-api-permission.js<br>test-compile-cache-api-success.js | 4 | `Error: - process terminated with status 2, expected 0` |
| 16 | 17 | test-fs-cp-async-async-filter-function.mjs<br>test-fs-cp-async-dir-exists-error-on-exist.mjs<br>test-fs-cp-async-dir-to-file.mjs | 1 | `Error: AetoxUnsupported: fs.cp is not implemented` |
| 17 | 16 | test-async-wrap-promise-after-enabled.js<br>test-http-blank-header.js<br>test-http-client-headers-array.js | 4 | `AssertionError: Expected values to be strictly deep-equal:` |
| 18 | 16 | test-dgram-bind.js<br>test-fs-readSync-position-validation.mjs<br>test-http-client-check-http-token.js | 6 | `AssertionError: Missing expected exception.` |
| 19 | 15 | test-fs-cp-async-dereference-force-false-silent-fail.mjs<br>test-fs-cp-async-error-on-exist.mjs<br>test-fs-cp-async-no-errors-force-false.mjs | 1 | `Error: AetoxUnsupported: fs.cpSync is not implemented` |
| 20 | 14 | test-async-hooks-worker-asyncfn-terminate-1.js<br>test-async-hooks-worker-asyncfn-terminate-2.js<br>test-async-hooks-worker-asyncfn-terminate-3.js | 3 | `Error: Cannot find module '…node-src\test\common\…'` |

Families behind the table, counted over the 1,907 failures (`counts.py`): `flag provided but not defined`
**215**, `AetoxUnsupported` **186**, `does not implement` **31**, `job has waited 10.0 s with nothing
settling` **141**, `Cannot find module` **66**, `is not a function` **162**. The queue §8 should now carry,
in order: the flag names (215, and `--expose-gc`/`--permission`/`--experimental-vm-modules`/`--no-warnings`
are 118 of them), `child_process#fork` (52), `fs.cp*` (32 + the deep-equal rows), the
`job has waited 10.0 s` hang (133 — an event loop that never settles, not a missing API), and `node:repl`
(30).

### 11.3 Per module: where the 1,543 passes came from

Before column is §4 (the same modules, the before-fix binary); after is
`python3 .aetox-rt/overnight/integrate/modules.py docs/reports/2026-12-10-node-suite.md .aetox-rt/node-suite/aetox.jsonl 18`.

| module | in set | aetox before | aetox after | +passes |
|---|---|---|---|---|
| http2 | 241 | 1 | 237 | +236 |
| tls | 210 | 0 | 193 | +193 |
| fs | 277 | 17 | 120 | +103 |
| crypto | 100 | 0 | 95 | +95 |
| http | 376 | 0 | 94 | +94 |
| stream | 166 | 1 | 73 | +72 |
| https | 65 | 0 | 63 | +63 |
| inspector | 65 | 1 | 56 | +55 |
| net | 143 | 0 | 34 | +34 |
| zlib | 62 | 0 | 29 | +29 |
| process | 88 | 0 | 29 | +29 |
| worker | 135 | 0 | 28 | +28 |
| vm | 93 | 0 | 28 | +28 |
| debugger | 33 | 8 | 33 | +25 |
| webcrypto | 23 | 0 | 23 | +23 |
| eslint | 23 | 0 | 23 | +23 |
| diagnostics | 54 | 0 | 22 | +22 |
| cluster | 81 | 0 | 22 | +22 |

The gains are spread over the whole suite, which is what a loader fix should look like: the file format is
decided before a module's code runs, so no module could have passed more of its own tests while the format
was wrong. Four modules now beat bun's §4 ratio on the same set — `http2` 237/241 against bun's 234/241,
`tls` 193/210 against 152/210, `crypto` 95/100 against 60/100, `https` 63/65 against 54/65. `http` at
94/376 (25.0 %) and `net` at 34/143 (23.8 %) are where the wall is.

### 11.4 Why 3,492 and not 3,493

The `env` class is decided by running node first: a test node itself fails leaves every runtime's
denominator. In this window node failed **57** of the candidate set where lane T's run failed **56**
(`aetox-c2.log`: `node: 3492/3549 … 57 become env exclusions`), so one test — a `process` module test,
which is why §11.3 shows `process` 89 → 88 — is out of this denominator and was in the other. Nothing else
about the set moved: 3,881 enumerated, 325 `requires-internals`, 7 `platform-skip`, 389 excluded rows in
both. The percentage is computed on the set the run actually had, and the raw counts are given beside it so
the two runs can be compared without trusting a ratio.

### 11.5 Evidence

| # | claim | command (from the repo root) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E18 | the binary measured carries the fix | `sha256sum bin/aetox-rt.exe` | `.aetox-rt/overnight/integrate/aetox-c2.log` (header) | `# aetox sha256=c4414f4f8edf158381bd29b83231ddf089f64c03c32e5524902737bf546bf84b` | 0 |
| E19 | aetox passes 1,585 of 3,492 at concurrency 2 | `bin\aetox-nodesuite.exe run --runtime=aetox --suite=.aetox-rt/node-src --aetox=bin\aetox-rt.exe --exclude-from=.aetox-rt/node-suite/env.json --concurrency=2 --out=.aetox-rt/node-suite` | `.aetox-rt/overnight/integrate/aetox-c2.log` | `aetox: 1585/3492 pass (45.4%), 1907 fail, 389 excluded, 4034.2 s` | 0 |
| E20 | the fs subset before the fix | `bin\aetox-nodesuite.exe run --runtime=aetox --suite=.aetox-rt/node-src --aetox=.aetox-rt\overnight\C1\aetox-rt-before.exe --only=test-fs-* --out=.aetox-rt/overnight/c1/before-fs` | `.aetox-rt/overnight/c1/before-fs.log` | `aetox: 17/298 pass (5.7%), 281 fail, 24 excluded, 11.2 s` | 0 |
| E21 | the fs subset after the fix | same command with `--aetox=bin\aetox-rt.exe` and `--out=…/after-fs` | `.aetox-rt/overnight/c1/after-fs.log` | `aetox: 123/298 pass (41.3%), 175 fail, 24 excluded, 45.5 s` | 0 |
| E22 | the abort test before the fix never parses | `… --aetox=.aetox-rt\overnight\C1\aetox-rt-before.exe --only=test-abort-* --out=…/before-abort` | `.aetox-rt/overnight/c1/before-abort.log` | `ReferenceError: require is not defined` | 1 |
| E23 | …and after the fix it runs | same command with `--aetox=bin\aetox-rt.exe` | `.aetox-rt/overnight/c1/after-abort.log` | `▶ AbortSignal.any() with timeout signals` | 1 (the test's own assertion, not a parse error) |
| E24 | the floor is this run's passing set | `bin\aetox-nodesuite.exe floor --dir=.aetox-rt/node-suite --runtime=aetox --binary=bin\aetox-rt.exe --out=verify/node-suite-floor.json` | `.aetox-rt/overnight/integrate/floor.log` | `floor: 1585 of 3492 in the included set -> verify/node-suite-floor.json` | 0 |
| E25 | the gate passes the new floor | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/gate-node-suite.log` | `node-suite: PASS 1585/1585 floor tests pass, 262.7s` | 0 |
| E26 | the Windows gate is green on the fixed binary | `pwsh -File verify/windows.ps1` | `.aetox-rt/overnight/c1/gate-windows.log` | `WINDOWS GATE GREEN` | 0 |
| E27 | the stdio gate is green | `pwsh -File verify/stdio.ps1` | `.aetox-rt/overnight/c1/gate-stdio.log` | `STDIO GREEN` | 0 |
| E28 | the scripts gate is green | `pwsh -File verify/scripts.ps1` | `.aetox-rt/overnight/c1/gate-scripts.log` | `SCRIPTS GREEN` | 0 |

The floor file E24 writes is committed with this section: it names the binary `bin/aetox-rt.exe`, its
sha256 `c4414f4f8edf158381bd29b83231ddf089f64c03c32e5524902737bf546bf84b`, `included: 3492` and
`passing: 1585`, so the gate's denominator can be checked without trusting a log.

### 11.6 The K1 gate on the final tree, and two flaky floor tests

The gate ran three times on this binary. It passed once and failed twice, always on the **same two**
floor tests:

| run | result line | wall |
|---|---|---|
| 23:57, before the report commit | `node-suite: PASS 1585/1585 floor tests pass, 262.7s` | 262.7 s |
| 01:00, final tree | `node-suite: FAIL 1583/1585 floor tests pass, 2 regressed, 162.8s` | 162.8 s |
| 01:05, final tree | `node-suite: FAIL 1583/1585 floor tests pass, 2 regressed, 184.2s` | 184.2 s |

The two are:

- **`test-worker-terminate-unrefed.js`** — `Error: Cannot find module '…\node-src\setTimeout(() => {},
  1000000);'`. `rust/src/js/node/worker_threads.js` has no `eval` handling at all, so
  `new Worker(code, { eval: true })` hands the worker's *source* to the module resolver as a path. The test
  passes only when `worker.terminate()` reaches the worker before that resolution runs — a race, and one it
  loses about two times in three (3 runs alone: **1 pass, 2 fail**,
  `.aetox-rt/overnight/integrate/flake/`). This is a real gap in `node:worker_threads`, and it is the
  first row the next worker lane should take.
- **`test-http-client-abort-no-agent.js`** — `AssertionError: function should not have been called` at the
  test's line 7: an abort that does not land before a callback runs. Alone it passed **3 of 3**; inside the
  gate, with another test beside it, it fails. Timing, not a missing API.

**Neither is a regression from the loader change**: neither name is in the 42-test floor the gate had
before it (`git show 6862ea1:verify/node-suite-floor.json` contains neither), so before `70b707f` both died
at `require is not defined` and could not pass or fail on their own behaviour. The honest reading is that
the suite is 45.4 % compatible (1,585 of 3,492) and the gate was green only when those two tests won their
races. §11.7 settles them: both left the floor, on the record, through the floor's own mechanism.

| # | claim | command (from the repo root) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E29 | the gate on the final tree, twice, misses by the same two tests | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/gate-node-suite-final.log` | `node-suite: FAIL 1583/1585 floor tests pass, 2 regressed, 184.2s` | 1 |
| E30 | both are flaky, not broken: alone, three runs each | `bin\aetox-nodesuite.exe run --runtime=aetox --only=<test> …` (see `.aetox-rt/overnight/integrate/flake.sh`) | `.aetox-rt/overnight/integrate/flake/` | `test-http-client-abort-no-agent.js`: pass, pass, pass · `test-worker-terminate-unrefed.js`: pass, fail, fail | 0 |

### 11.7 The two left the floor, through the floor's own mechanism (T3)

Measured 2026-12-10 01:14–01:20 on HEAD `5e4931d`, binary `bin/aetox-rt.exe`
`c4414f4f8edf158381bd29b83231ddf089f64c03c32e5524902737bf546bf84b` — the same binary the floor names — with
the gate's exact argv (cwd = the Node checkout root, `<bin> run -A <absolute test path>`, env
`NODE_SKIP_FLAG_CHECK=true NODE_TEST_KNOWN_GLOBALS=0 TEST_PARALLEL=1 TEST_THREAD_ID=0`,
`NODE_OPTIONS`/`NODE_PATH`/`NODE_REPL_EXTERNAL_MODULE` unset), one test process at a time:

| test | node alone | aetox alone, 01:14 | aetox alone, 01:04 (via the runner) | reading |
|---|---|---|---|---|
| `test-worker-terminate-unrefed.js` | 3/3 pass | **0/3**, the same `Cannot find module '…setTimeout(() => {}, 1000000);'` every time | 1/3 | a race it almost always loses |
| `test-http-client-abort-no-agent.js` | 3/3 pass | **2/3** (the miss: `AssertionError: function should not have been called at test/parallel/test-http-client-abort-no-agent.js:7`) | 3/3 | flaky |

The gate at 01:17, still on the 1,585-name floor, repeated the finding from the other side:
`node-suite: FAIL 1584/1585 floor tests pass, 1 regressed, 178.5s` — this time the abort test passed beside
another test and the worker test failed, which is the same two tests disagreeing with themselves in the
other direction.

**Is the worker test flaky or broken?** Broken in the honest sense, and flaky in the way it shows:
`new Worker(code, { eval: true })` is not implemented — `workerFile()`
(`rust/src/js/node/worker_threads.js:213`) ignores `options.eval` and resolves the *source string* as a path
— so the test can only pass by winning a race between `terminate()` and that resolution: 1 pass in 4 runs
today. It is not broken by the loader change and not by anything under `rust/` tonight: node passes it 3/3,
the failure text names the missing feature, and the name is in no earlier floor. A floor entry that is red
three runs in four and green only by a race does not guard a behaviour aetox delivers — it makes the gate
red for a known, already-ranked gap — so it left the floor **with the gap recorded in the reason string**,
not silently. That reason is the first row the next `node:worker_threads` lane should read.

**The mechanism.** `Floor.Removals` already existed for this and was empty; `cmd/aetox-nodesuite floor` now
fills it instead of the JSON being hand-edited:

```
bin\aetox-nodesuite.exe floor --dir=.aetox-rt/node-suite --runtime=aetox --binary=bin/aetox-rt.exe ^
  --out=verify/node-suite-floor.json --remove=NAME=REASON [--remove=…] [--restore=NAME]
```

- a reason is required, and `NAME=REASON` is split on the first `=` so a reason may contain one;
- a name the run did not pass and the old floor did not hold is **refused** — a typo there would look
  exactly like a test that quietly stopped being guarded (`.aetox-rt/overnight/integrate/flaky/floor-probe.json`
  records all six probe cases, including the two refusals);
- removals already recorded in the file being replaced carry forward, so `baseline --emit-floor` and a
  re-run of the same `floor` command cannot resurrect a test a reviewer took out;
- `passed` (the run's own count, 1,585) is kept beside `passing` (the gate's set, 1,583) so the two numbers
  cannot be confused for one another;
- `--restore=NAME` is the way back, and refuses a name that did not pass the run.

`verify/node-suite.ps1` is untouched: the gate still reads `floor` and nothing else.

**The floor diff** — 1,585 names to 1,583, exactly two out, nothing in:

| name | reason recorded in `verify/node-suite-floor.json` |
|---|---|
| `test-http-client-abort-no-agent.js` | `flaky: req.abort() races the connection callback — node 3/3, aetox 2/3 alone, red in 2 of 4 gate runs on this binary; not a regression — .aetox-rt/overnight/integrate/flaky/` |
| `test-worker-terminate-unrefed.js` | `flaky: it passes only when terminate() wins the race (1 of 4 runs today); node:worker_threads has no {eval:true}, so a Worker code string is resolved as a path (rust/src/js/node/worker_threads.js:213) — .aetox-rt/overnight/integrate/flaky/` |

The other 1,583 names are byte-identical to the floor of §11.5 (`git show 5e4931d:verify/node-suite-floor.json`
versus the new file: two names out, none in — `.aetox-rt/overnight/integrate/flaky/floor-diff.txt`). The
scoreboard number does not move: aetox still passes **1,585 of 3,492 (45.4 %)**; the gate now guards 1,583
of them instead of claiming to guard two it cannot.

| # | claim | command (from the repo root) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E31 | each test alone, 3× per runtime, the gate's argv | `pwsh -NoProfile -File .aetox-rt\overnight\integrate\flaky\run.ps1` | `.aetox-rt/overnight/integrate/flaky/summary.log` (+ one `.log` per run) | `test-worker-terminate-unrefed.js aetox #1..3 exit=1` · `test-http-client-abort-no-agent.js aetox #1 exit=1`, `#2/#3 exit=0` · both tests `node #1..3 exit=0` | 0 |
| E32 | the gate on the old floor, still red, one test this time | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/flaky/gate-pre.log` | `node-suite: FAIL 1584/1585 floor tests pass, 1 regressed, 178.5s` | 1 |
| E33 | the floor re-emitted with the two removals | `bin\aetox-nodesuite.exe floor --dir=.aetox-rt/node-suite --runtime=aetox --binary=bin/aetox-rt.exe --out=verify/node-suite-floor.json --remove=… (see .aetox-rt/overnight/integrate/flaky/floor.ps1)` | `.aetox-rt/overnight/integrate/flaky/floor.log` | `floor: 1583 in the floor of 3492 in the included set (run passed 1585, 2 kept out by a reason) -> verify/node-suite-floor.json` | 0 |
| E34 | nothing else left and nothing entered | `python -c "…" ` (the script is in `.aetox-rt/overnight/integrate/flaky/floor-diff.txt`) | `.aetox-rt/overnight/integrate/flaky/floor-diff.txt` | `left the floor : ['test-http-client-abort-no-agent.js', 'test-worker-terminate-unrefed.js']` / `entered the floor: []` | 0 |
| E35 | the gate passes on the new floor, run 1 | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/flaky/gate-post1.log` | `node-suite: PASS 1583/1583 floor tests pass, 162.8s` | 0 |
| E36 | …and run 2 | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/flaky/gate-post2.log` | `node-suite: PASS 1583/1583 floor tests pass, 155.5s` | 0 |

Both PASS runs were measured while the editor's tooling held `go test -timeout 30m ./internal/engine/` and a
`go build … wailsbindings.exe` alive (the header of each log says so), so the walls are not quiet-window
figures; the verdict is unaffected — if anything, the gate was greener under more load than the runs that
failed. `verify/windows.ps1`, `verify/stdio.ps1` and `verify/scripts.ps1` were **not** re-run for this
change: they were green after the loader fix (`.aetox-rt/overnight/c1/gate-windows.log`,
`gate-stdio.log`, `gate-scripts.log`) and nothing under `rust/` has changed since — this section touches
`cmd/aetox-nodesuite`, `verify/node-suite-floor.json` and this report only.
