# Lane T — the Node test suite as a compatibility instrument

Research note written before any runner code, 2026-12-09. Lane T of the overnight run
(`docs/specs/2026-12-10-overnight-brief.md` §5.2).

Everything below was read from source or docs, not recalled. Paths in `backticks` are the
files I opened; the URL is where I got them.

---

## 1. Sources actually read

| # | What | URL | Local copy |
|---|---|---|---|
| S1 | Node v22.23.2 test runner (V8-derived) | https://raw.githubusercontent.com/nodejs/node/v22.23.2/tools/test.py | `.aetox-rt/research/test.py` |
| S2 | Node `test/testpy/__init__.py` — how a JS test's command line is built | https://raw.githubusercontent.com/nodejs/node/v22.23.2/test/testpy/__init__.py | `.aetox-rt/research/testpy__init__.py` |
| S3 | Node `test/parallel/testcfg.py` (6 lines: points at testpy) | in the checkout, `test/parallel/testcfg.py` | — |
| S4 | Node `test/parallel/parallel.status` — Node's own skip/flaky list | in the checkout | — |
| S5 | Deno runner | https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/mod.rs | `.aetox-rt/research/.deno_mod_rs.txt` |
| S6 | Deno config format + semantics | https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/README.md · https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/schema.json | `.deno_readme.txt`, `.deno_schema.txt` |
| S7 | Deno allowlist (293 KB, sampled) | https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/config.jsonc | — |
| S8 | Bun vendored Node tests — the rule in Bun's own words | https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/parallel/CLAUDE.md | `.bun_para_claude.md` |
| S9 | Bun vendored tree contents | https://api.github.com/repos/oven-sh/bun/contents/test/js/node/test · `.../test/parallel` | — |
| S10 | Bun vendored harness | https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/common/index.js | `.bun_test_common_index.txt` |
| S11 | Bun `test/js/node/test/.gitignore` | https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/.gitignore | `.bun_.gitignore.txt` |
| S12 | Deno's daily tracker (reference only) | https://node-test-viewer.deno.dev/ | — |

Not read, and therefore not relied on: Bun's internal CI scheduler (`scripts/runner.node.mjs`
and friends) — the vendoring rule in S8/S11 is enough to state Bun's exclusion policy, and my
numbers for bun come from my own runner anyway (§4).

---

## 2. Node's own runner — the reference semantics

### 2.1 Which files count

`testpy/__init__.py:36`: `LS_RE = re.compile(r'^test-.*\.m?js$')`.

So Node's `test/parallel` section is `test-*.js` and `test-*.mjs` only. `.cjs` is **not**
enumerated. In v22.23.2 `test/parallel` there are 0 `.cjs` files (3719 `.js`, 162 `.mjs`), so
this note's runner enumerates `.cjs` too without changing v22's set — it only matters if the
suite is re-targeted at v24+ (D2 says re-target only after K1 ≥ 70%).

### 2.2 `// Flags:`

`testpy/__init__.py:35`: `FLAGS_PATTERN = re.compile(r"//\s+Flags:(.*)")`, then

```python
flags_match = FLAGS_PATTERN.search(source)      # .search → FIRST match only
flags = flags_match.group(1).strip().split()    # no quoting, no shell
result = [node] + flags + [self.file]           # testpy:59, 89, 94
```

Three consequences I implement exactly:
- **first** `// Flags:` line only, anywhere in the file (`search`, not per-line loop);
- split on whitespace — a flag value containing a space cannot be expressed (it isn't, in the
  suite);
- the flags go **between the binary and the test path**, so the test path is the last argv.

`tools/test.py:782-785` also exports `NODE_SKIP_FLAG_CHECK=true` to the child so
`test/common/index.js` does not re-check the flags; `Execute()` (`test.py:770-776`) strips
`NODE_PATH` and `NODE_REPL_EXTERNAL_MODULE` from the child environment; `test.py:73` pops
`NODE_OPTIONS` from the runner's own environment. `Run()` (`test.py:603-610`) adds
`TEST_SERIAL_ID`, `TEST_THREAD_ID`, `TEST_PARALLEL`.

### 2.3 Working directory — the fact I would have guessed wrong

`tools/test.py:711` → `subprocess.Popen(args = popen_args, **rest)` and `rest` is
`stdin/stdout/stderr/env/preexec_fn` (`test.py:811-820`). **There is no `cwd=` anywhere in
`Execute`, `RunProcess` or `TestCase.RunCommand`** — I grepped for `cwd` and `chdir` and the
only `abspath`/`chdir`-family hits are path prefixing and `GetVm`. So the test inherits
whatever directory `tools/test.py` was started in, which is the **Node repository root** (it is
invoked as `python tools/test.py …` from the root, and `test.py:1651` derives
`workspace = abspath(join(dirname(sys.argv[0]), '..'))` for the default `test/` root).

**Decision D-T1: cwd = the root of the Node checkout** (`.aetox-rt/node-src`), i.e. the
directory that holds `test/`. Not `test/parallel`, not `test/`.

### 2.4 Pass / fail

`tools/test.py:584` `IsFailureOutput` → `output.exit_code != 0`; `:644-654` crash = Windows
`0x80000000 & exit_code` with no low bits, timeout = killed by the runner; `:633-642`
`UnexpectedOutput()` compares PASS/FAIL/TIMEOUT/CRASH against the expected outcomes from
`parallel.status`. Node's `test/parallel/parallel.status` lists 4 unconditional `SKIP`s and a
handful of `PASS, FLAKY` (plus win32-specific `SKIP`s: `test-fs-cp-sync-error-on-exist`,
`test-fs-cp-sync-symlink-points-to-dest-error`, `test-fs-cp-async-symlink-points-to-dest`,
`test-fs-cp-sync-unicode-folder-names`).

**Decision D-T2: a test passes iff it exits 0 and was not killed by the timeout** — Node's rule
minus the status-file negotiation, which only exists because Node's own tree has flaky tests.
Flaky handling is not in scope tonight; a flaky test that fails counts as failed for everyone,
which is the conservative direction for a floor.

---

## 3. Deno

Runner: Rust, `tests/node_compat/mod.rs`, driven by `cargo test node_compat`. Tests come from a
**git submodule** (`denoland/node_test`, `mod.rs:628`:
`test_suite_path = tests_path().join("node_compat/runner/suite")`).

- **Command**: `RUN_ARGS = ["run", "-A", "--quiet", "--unsafe-proto"]` (`mod.rs:32`); if the
  source contains `'node:test'` / `"node:test"` (`mod.rs:514`) it uses
  `TEST_ARGS = ["test", "-A", "--quiet", "--unsafe-proto", "--no-check"]` (`mod.rs:35`).
  So Deno gives **every** test full permissions (`-A`) and drops diagnostics.
- **`// Flags:`**: `Regex("^// Flags: (.+)$")`, first line only (`mod.rs:522, 598`), then each
  Node flag is **mapped** onto a Deno flag or dropped (`_ => {}`, `mod.rs:595`). Deno does not
  try to honour Node flag semantics; it translates what it has an equivalent for.
- **cwd**: `cmd.current_dir(&self.test_suite_path)` (`mod.rs:699`) — the **suite root**, which
  for the `denoland/node_test` submodule is Node's `test/` directory itself. This differs from
  Node's own runner (§2.3) by one level. Noted, not copied: the brief says match Node.
- **Pass**: `output.status.success()` (`mod.rs:710`) against `wait_with_output_and_timeout`;
  a config entry may declare an expected failure (`exit_code`, `output` wildcard,
  `mod.rs:968-974`) or `flaky` (up to 3 attempts).
- **What Deno excludes, and why**: `config.jsonc` is an **allowlist of tests Deno expects to
  pass** (README §"Configuration file": *"The items listed in there are checked in CI"*), not a
  denylist of everything. A test absent from it is not tracked at all. Entries carry
  `{"ignore": true, "reason": "…"}` with a prose reason per test, and per-OS booleans
  `windows`/`darwin`/`linux`. The reasons in S7 fall into five families, which is the taxonomy I
  reuse in §5:
  1. **Node-internal bindings** — `internalBinding('zlib').Zlib`, `internal/modules/esm/assert`,
     `internal/modules/esm/resolve.legacyMainResolve`: *"not implemented in Deno"*.
  2. **Node-specific CLI flags** — `--require`/`--import` preload, `--experimental-print-required-tla`,
     `--trace-require-module`: Deno does not implement the flag, so the test cannot be run.
  3. **Module-system defaults that differ by design** — *"fixtures rely on Node's implicit
     CommonJS detection for `.js` files without a package.json; Deno defaults to ESM"*.
  4. **Diagnostics text** — tests asserting Node's `ExperimentalWarning` stderr wording.
  5. **Platform/behaviour of the runner itself** — e.g. `test-esm-repl-imports.js` ignored
     because *"previously passed only because the test runner did not await Node-style `done`
     callbacks, which masked the failing assertion"*. That last one is the best argument in the
     whole research for D-T2: the pass rule has to be exit code, and the harness shim must not
     paper over `common.mustCall`.

## 4. Bun

- Bun **vendors** Node's tests: `test/js/node/test/` holds `common/`, `fixtures/`, `parallel/`,
  `sequential/`, `sqlite/` (`S9`). `parallel/` alone has ≥1000 files, 902 of them `test-*.js`
  (the GitHub contents API stops at 1000 entries, so that is a floor, not a count).
- **How a test is run**: `test/js/node/test/parallel/CLAUDE.md` (S8), verbatim — *"These are
  Node.js compatibility tests **not written by Bun**, so we cannot modify these tests"* ·
  *"The tests pass by exiting with code 0"* · *"`bun bd test <file-path>` does **not** work
  since these tests are meant to be run directly without the Bun test runner"*. So Bun executes
  `bun <file>` and judges by exit code — the same rule as §2.4 and as my runner. It is also why
  my `--runtime=bun` invocation is `bun <flags…> <file>`, not `bun test <file>`.
- **What Bun excludes, and why**: by **not vendoring the file**. `test/js/node/test/.gitignore`
  (S11) additionally excludes fixtures trees Bun does not carry (`fixtures/wpt/*` except
  `url/`, `fixtures/tools`, `fixtures/v8-coverage`, `fixtures/source-map`, most of
  `fixtures/snapshot`, `fixtures/repl*`) and — the tell — **`**/fails.txt`**, a gitignored
  per-directory list of tests that are known to fail. So Bun's policy is:
  included = present in the tree; a failing test is either never vendored or listed in a
  `fails.txt` that CI reads. The audit (`docs/reports/2026-12-09-audit-vs-bun-node.md` §4.1)
  reports Bun's per-module ratio as passing/total vendored (fs 349/358) — consistent with
  "vendor only what you pass" and with the fact that the missing 9 were never checked in.
- Consequence for lane T: Bun's published per-module ratios are **not comparable** to a
  same-input measurement, because the denominator is Bun's own choice. Mine is one fixed
  included set (§5) run by one runner on all four runtimes.

---

## 5. What lane T excludes, and how it is decided **before** running

The brief's rule: every exclusion must be decidable without running the test on the runtime
under test, and recorded with a reason. Node's `status` file is the reference for the shape
(`name: SKIP`), Deno's `config.jsonc` for the reason text. A test is excluded when **any** of
these holds, checked in this order:

| # | Class | Decided by | Why it is not a runtime's fault |
|---|---|---|---|
| X1 | `platform-skip` | Node's own `test/parallel/parallel.status`, the sections that match this machine (`[true]`, `[$system==win32]`, `[$arch==…]`) → `SKIP` entries | Node itself does not run them here; including them would measure the OS |
| X2 | `requires-internals` | `// Flags:` contains `--expose-internals` / `--expose-gc` / `--expose-webcrypto`, **or** the source contains `internalBinding(` / `require('internal/` / `require("internal/` / `--experimental-*-internals` | these reach Node's private C++/JS bindings, which no re-implementation ships (Deno's family 1) |
| X3 | `requires-flag-unsupported` | `// Flags:` names a flag the runtime under test does not accept (per-runtime table, §5.2) | the test cannot be started at all; it is a flag-surface gap, reported separately, not a compat failure |
| X4 | `env` | the test **fails on node itself** on this machine, in this run | the reference runtime disagrees with the test; nothing else can be held to it |

X1–X3 are static. X4 is the only one that needs a run, and it is decided **by node**, never by
the runtime under test — which is exactly the brief's rule and the reason the node baseline is
the sanity gate: node must pass ≥95% of what survives the static filters, or the runner is
wrong.

X4 is also the one that could hide a real difference if misapplied, so it is recorded per test
with node's exit code and first stderr line, and the excluded list ships in the report.

### 5.1 Nothing is skipped to make a number look better

The floor file (`verify/node-suite-floor.json`) contains the aetox-passing set, so a test can
only ever leave a runtime's denominator through X1–X4 — all recorded with a machine-readable
class plus a reason string. A test that node passes and aetox fails stays in the denominator.

### 5.2 Per-runtime flag table (X3)

Derived from each runtime's own `--help`/docs, not from the test source:

| Flag family | node | aetox | bun | deno |
|---|---|---|---|---|
| `--expose-internals`, `--expose-gc`, `--expose-webcrypto` | yes | no | partial | no |
| `--experimental-*` (per-flag) | yes | a few | many | few |
| `-A` / permissions (`--allow-fs`, `--allow-net`, `--allow-env`, `--allow-run`) | — (`--permission`) | yes | no | yes |
| `--inspect*`, `--inspect-brk` | yes | per `rust/src/inspector.rs` | yes | yes |

The runner ships this table as data (`internal/nodesuite/flags.go`) so a new flag is a one-line
change, and so the report can say *which* flag excluded a test.

---

## 6. What the runner does, in one paragraph

Enumerate `test/parallel/test-*.{js,mjs,cjs}` → parse the first `// Flags:` (D-T1/T2 of §2.2) →
classify X1/X2/X3 statically → run `<runtime> <flags…> <abs test path>` with **cwd = the Node
checkout root** (§2.3), `NODE_OPTIONS`/`NODE_PATH`/`NODE_REPL_EXTERNAL_MODULE` removed,
`NODE_SKIP_FLAG_CHECK=true`, 60 s timeout, concurrency = cores/2 → pass iff exit 0 and not
killed (§2.4) → node's own failures become class X4 and leave every runtime's denominator →
one JSONL row per test per runtime, one Markdown summary per module.

Runtimes: `node` (the reference), `aetox`, `bun`, `deno` — the same set, the same runner, the
same cwd. Bun is invoked as `bun <file>` (§4); deno as `deno run -A <file>` (§3); aetox as
`aetox-rt <file>` with explicit grants (§7) until lane S lands `-A`.

---

## 7. The aetox invocation tonight

Lane S has not landed, so there is no `-A`. The grant set is the minimum that lets a Node test
touch its own tree and a loopback port:

```
--allow-fs=<node-src> --allow-fs=<tmp> --allow-net=127.0.0.1 --allow-net=localhost
--allow-env=* --allow-run=*
```

`--allow-run=*` is deliberate: `test/common/child_process.js` spawns `node` for fixtures, and
without it those tests fail for a reason that is not compatibility. This is recorded in the
report as a deviation from the final `-A` measurement, and the floor file is regenerated under
`-A` when lane S merges.
