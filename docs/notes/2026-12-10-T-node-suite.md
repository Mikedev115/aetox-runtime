# Lane T — Node's own test suite as the compatibility instrument (K1)

2026-12-10 · lane T of the overnight run · suite: Node **v22.23.2**, commit `aa4c77582be995286fc6e00aaf530dc7ade102a9`
(`git -C .aetox-rt/node-src describe --tags --exact-match` → `v22.23.2`)

This note is the record of **why** `internal/nodesuite` and `cmd/aetox-nodesuite` are shaped the way
they are. The Go code was written before this note by the orchestrator; every claim below was checked
against the source named next to it, and §6 lists the three places where the evidence changed the code.

Two things are deliberately *not* here: numbers (they are in `docs/reports/2026-12-10-node-suite.md`)
and any claim about a file I did not open.

---

## 1. What I read

| source | URL | what it settled |
|---|---|---|
| Node `tools/test.py` @ v22.23.2 | https://raw.githubusercontent.com/nodejs/node/v22.23.2/tools/test.py | pass rule, the child's environment, cwd, where stdout/stderr go, thread ids, timeout, status-file loading, the condition grammar |
| Node `tools/utils.py` @ v22.23.2 | https://raw.githubusercontent.com/nodejs/node/v22.23.2/tools/utils.py | `GuessOS()` → `win32` (not `windows`), `ReadLinesFrom()` — comment stripping |
| Node `test/testpy/__init__.py` @ v22.23.2 | https://raw.githubusercontent.com/nodejs/node/v22.23.2/test/testpy/__init__.py | the `// Flags:` regex, the file-name regex, one-directory listing, argv order |
| Node `test/parallel/parallel.status` | in the checkout, `v22.23.2` | the real conditions the parser must evaluate |
| Deno `tests/node_compat/README.md` | https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/README.md | `config.jsonc` shape and per-test options |
| Deno `tests/node_compat/mod.rs` | https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/mod.rs | `RUN_ARGS`/`TEST_ARGS`, `node:test` detection, flag mapping, ignored directories, pass rule, cwd, timeout |
| Bun `test/js/node/test/parallel/CLAUDE.md` | https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/parallel/CLAUDE.md | how Bun intends its vendored copy to be run |
| Bun `test/js/node/test/.gitignore` | https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/.gitignore | the per-directory `fails.txt` skip list |
| Bun `test/js/node/test/` (dir listing) | https://api.github.com/repos/oven-sh/bun/contents/test/js/node/test | which Node directories Bun vendors at all |

Line numbers are as the files read on 2026-12-09. Deno's and Bun's tree are cited at `main`, which moves;
the symbol names quoted here are what to search for when a line has shifted.

Pointers the brief names, not read by me: `https://node-test-viewer.deno.dev/` (the daily tracker
Deno publishes; the README above gives its current address as
`https://node-test-viewer.deno.deno.net/results/latest`).

---

## 2. Node's own runner — the semantics the Go runner reproduces

Read from `tools/test.py` and `test/testpy/__init__.py` at v22.23.2. The line numbers below were
checked with `git -C .aetox-rt/node-src show HEAD:<path> | grep -n`.

**Enumeration.** `ParallelTestConfiguration` inherits `SimpleTestConfiguration.Ls()`
(`testpy/__init__.py:110`), which is `os.listdir(path)` filtered by `LS_RE = re.compile(r'^test-.*\.m?js$')`
(`:36`). One directory, no recursion, `.js` and `.mjs` only. v22.23.2's `test/parallel` holds 3,719 `.js`
and 162 `.mjs` and **no `.cjs`**, so a `.cjs` arm in the regex changes nothing today and costs nothing later.

**The `// Flags:` header.** `FLAGS_PATTERN = re.compile(r"//\s+Flags:(.*)")` (`:35`), used with
`.search()` — the **first** match anywhere in the file wins, and the captured tail is split on plain
whitespace (`flags = flags_match.group(1).strip().split()`). A flag whose value contains a space cannot
be expressed; no test in v22.23.2 does it. Everything else is a word: `--require ./test/fixtures/x.js`
is two argv words, which is why the runner only asks "is this word a flag" for words starting with `-`.

**argv.** `GetCommand()` (`:59`) returns `[vm] + flags + [self.file]`, where `self.file` is built from
the repository root and the test's relative path (`SimpleTestConfiguration.ListTests`) — an absolute
path. Nothing is inserted between the binary and the test's own flags, and no flag is ever dropped.

**cwd.** `Execute()` calls `subprocess.Popen(args=popen_args, **rest)` (`tools/test.py:711-714`) with no
`cwd=` argument, and nothing in `tools/test.py` calls `os.chdir` — the child inherits the runner's
working directory, which is the Node checkout root when you run `python tools/test.py …` from it. This
is also the directory `require('../common')` and `test/fixtures/…` relative paths are written against.

**The environment.** `os.environ.pop('NODE_OPTIONS', None)` at module scope; `Execute()` deletes
`NODE_PATH` and `NODE_REPL_EXTERNAL_MODULE` from its copy and adds `NODE_SKIP_FLAG_CHECK = "true"`
(`:774-785`) so `test/common/index.js` does not re-parse the flags header (that check is
`test/common/index.js:92`). Per test it adds `TEST_SERIAL_ID`, `TEST_THREAD_ID`,
`TEST_PARALLEL` (`:606-609`). `test/common/tmpdir.js:41` keys the test's temp directory off
`TEST_SERIAL_ID || TEST_THREAD_ID`, and `test/common/index.js:995` throws instead of handing out a
fixed port when `TEST_PARALLEL` is set — both matter because two tests run at once.

**stdout/stderr.** Two `tempfile.mkstemp()` files (`:763-764`), not pipes: a pipe stays open for as long
as any grandchild holds it, and the runner would then block on a test that has already finished.

**Pass.** `Test.IsFailureOutput` is `output.exit_code != 0` (`:584`). A timeout is a failure. There is no
output matching: a test that prints the wrong thing but exits 0 passes in Node's own runner too.

**`parallel.status`.** `TestSuite.GetTestStatus` reads `<root>/<section>.status` (`:852-855`) through
`ReadConfigurationInto` (`:1331`), which uses `RULE_PATTERN = re.compile(r'\s*([^: ]*)\s*:(.*)')`
(`:1326`) and `utils.ReadLinesFrom` (strip from the first `#`, trim, drop empty). Test names are keyed
without their extension (`NormalizePath`, `:1530`). Outcomes are unioned across every section whose
condition holds; the two that change what a runner must do are `SKIP` (Node does not run it here) and
`FAIL` (Node expects a failure). `PASS, FLAKY` changes nothing for a single run.

**Conditions.** A section header is boolean logic over *sets of strings*: a `$variable` stands for the
set holding its value, a bare word for itself, `true` for a non-empty set, `&&` intersects, `||` and `,`
union, `==` holds when the two sets intersect and `!=` when they do not. The variables are
`mode`, `system`, `arch`. `system` is `tools/utils.py GuessOS()`, which returns **`win32`** for Windows
and `macos` for Darwin — *not* `windows`/`darwin`.

---

## 3. Deno's runner (`tests/node_compat`)

Structure: `mod.rs` (the entry point, run as `cargo test node_compat`), `config.jsonc` (the list of tests
that must pass), `runner/suite/` (a git submodule — `github.com/denoland/node_test` — holding the vendored
Node tests).

- **Invocation.** `const RUN_ARGS: &[&str] = &["run", "-A", "--quiet", "--unsafe-proto"];` and
  `const TEST_ARGS: &[&str] = &["test", "-A", "--quiet", "--unsafe-proto", "--no-check"];`. Which one a
  file gets is decided by `uses_node_test_module(&source)`: a file that mentions `node:test` is run with
  `deno test`, everything else with `deno run`. This is not a style choice — `deno run` on a node:test
  file runs the file, defines the tests and **executes none of them**, then exits 0. Measured on this
  machine with `.tools/deno/deno.exe` 2.9.8: `deno run -A nt.mjs` printed nothing and exited 0, while
  `deno test -A --no-check nt.mjs` printed `ok | 1 passed`. Without the split the whole `test-runner-*`
  family would be scored as passing.
- **Flags.** `parse_flags()` matches `^// Flags: (.+)$` line by line and stops at the first match
  (slightly stricter than Node, which allows the marker mid-line). Each word is then *mapped*, not
  forwarded: V8 flags go into one `--v8-flags=a,b,c` argument, Node's compatibility flags
  (`--expose-internals`, `--no-warnings`, the `--tls-*`/`--use-*-ca` family, `--dns-result-order=`,
  `--title=`) go into `NODE_OPTIONS`, `--inspect=PORT` becomes Deno's `--inspect=127.0.0.1:PORT`, and
  **everything else is dropped silently** (`_ => {}`).
- **Pass.** `output.status.success()` for a normal test; `pty_output.exit_code == Some(0)` for the
  pseudo-tty tests; a timeout (`10 s`, `20 s` on macOS, overridable per test) is a failure.
- **cwd.** `cmd.current_dir(&self.test_suite_path)` — the vendored suite root, i.e. the same "repository
  root" Node's own runner gives its children.
- **Environment.** `NODE_TEST_KNOWN_GLOBALS=0`, `NODE_SKIP_FLAG_CHECK=1`, and `NODE_OPTIONS` carrying
  the mapped flags.
- **Exclusions.** Two mechanisms. (a) `IGNORED_TEST_DIRS` — directories that hold no runnable test:
  `addons, async-hooks, benchmark, cctest, common, doctool, embedding, fixtures, fuzzers, js-native-api,
  known_issues, node-api, overlapped-checker, report, testpy, tick-processor, tools, v8-updates, wpt`.
  (b) `config.jsonc` — one entry per test that is *expected* to pass, with optional `flaky` (retried up
  to 3×), `windows`/`darwin`/`linux` as `false` or as an expected-failure object `{exitCode, output}`,
  `reason`, `env`, `extraDenoArgs`, `timeoutMs`. A test absent from `config.jsonc` is not part of the
  number. This is a **per-runtime expectation file**: it records what Deno does, and it is edited when
  Deno improves.

### What the Deno column measures, and why it reads 0.5%

Deno's published compatibility number and this runner's Deno number are **different experiments**, and
the gap between them is almost entirely one mechanism:

| | Deno's own runner | this runner |
|---|---|---|
| files | the vendored copy, `tests/node_compat/runner/suite` (submodule `github.com/denoland/node_test`) | the stock v22.23.2 files |
| command | `deno run -A --quiet --unsafe-proto` / `deno test -A --quiet --unsafe-proto --no-check` (`RUN_ARGS`, `TEST_ARGS`) | `deno run -A` / `deno test -A --no-check` |
| `// Flags:` | parsed and **mapped**: V8 flags into `--v8-flags=a,b,c`, Node-compat flags into `NODE_OPTIONS`, `--inspect=PORT` into `--inspect=127.0.0.1:PORT`, everything else dropped by `_ => {}` (`parse_flags`) | each word passed through unchanged |
| result | the figure Deno publishes | 18 of 3,493 (0.5%) |

Measured, from `.aetox-rt/node-suite/deno.jsonl` (the four-runtime run in
`.aetox-rt/overnight/T/baseline-node-suite.log`, counted into `.aetox-rt/overnight/T/e7-clusters.log`),
the deno failures cluster as:

| tests | first error line |
|---|---|
| 2,958 | `error: Uncaught (in promise) ReferenceError: require is not defined` |
| 130 | `error: Test failed` |
| 88 | `error: Uncaught SyntaxError: Illegal return statement` |
| 44 | `error: unexpected argument '--expose-gc' found` |
| 29 | `error: unexpected argument '--permission' found` |
| 24 | `error: unexpected argument '--experimental-vm-modules' found` |
| 23 | `error: Uncaught SyntaxError: The requested module '../common/fixtures.js' does not provide an export named 'default'` |
| 21 | `error: unexpected argument '--no-warnings' found` |

2,958 of 3,475 failures are one thing: Node's repository has **no root `package.json`**
(`git -C .aetox-rt/node-src show HEAD:package.json` → *does not exist*), so Node itself treats these `.js`
files as CommonJS, while `deno run` treats a bare `.js` as ESM and leaves `require` undefined. The
`--expose-gc` / `--permission` / `--no-warnings` lines are the flag words Deno's `run` refuses and its own
runner would have mapped instead.

So the honest sentence for the report is: **Deno scores 0.5% here because this runner hands it the stock
files with the flags unchanged; that is not Deno's published compatibility figure, which is measured on
Deno's own vendored copy with the mapping above.** Both numbers are true of different experiments. The
same ESM/CJS mismatch is what aetox's largest failure cluster (3,061 × `ReferenceError: require is not
defined`) is made of.

## 4. Bun's runner (`test/js/node/test`)

Bun vendors a *subset* of Node's tests into its own repository: `test/js/node/test/` contains
`common/`, `fixtures/`, `parallel/`, `sequential/`, `sqlite/` and a `tsconfig.json` — Node's `addons`,
`node-api`, `js-native-api`, `cctest`, `wpt`, `pummel` never appear, because they test C++ addons, the
WPT harness or a debugger, none of which Bun implements.

- **Invocation.** `parallel/CLAUDE.md`: *"These are Node.js compatibility tests not written by Bun, so we
  cannot modify these tests"* and *"The tests pass by exiting with code 0"*; the documented way to run
  one is `bun bd <file-path>` with the explicit warning that `bun bd test <file-path>` **does not work**
  "since these tests are meant to be run directly without the Bun test runner".
- **What that means in practice on 1.4.5.** A file that imports `node:test` cannot be run directly:
  `.tools/bun/bun-windows-x64/bun.exe nt.mjs` fails with
  `error: Cannot use test outside of the test runner. Run "bun test" to run tests.` — while
  `bun test C:\…\nt.mjs` (an **absolute** path; Bun treats the argument as a filter over the files it
  scanned, so a path under a dot-directory matches nothing) prints `(pass) x` and exits 0. So for Bun the
  `node:test` split is needed in the opposite direction from Deno's: `bun <file>` runs everything else,
  `bun test <file>` runs the node:test files.
- **Pass.** Exit code 0, as `CLAUDE.md` says; the runner reads nothing else.
- **Exclusions.** `**/fails.txt` in the `.gitignore` — a per-directory list of known-failing tests,
  generated locally and deliberately **not** committed, so the repository carries no numbers and the
  pass count is whatever CI runs. Like Deno's `config.jsonc` this is per-runtime state, not a property of
  the suite.

## 5. What each excludes, and why

| category | Node | Deno | Bun | this runner |
|---|---|---|---|---|
| `--expose-internals` / `internalBinding()` / `require('internal/…')` | runs them (it is the implementation) | runs them, flag mapped into `NODE_OPTIONS`, and they fail | dropped from the vendored copy / in `fails.txt` | **excluded**, class `requires-internals` |
| `--permission` (31 tests) | runs | flag dropped, test fails | fails | runs; aetox rejects the flag, so it is marked `requires-flag-unsupported` |
| tests that fail on Node itself on this machine | — | per-test `windows: false` / expected-failure entries | `fails.txt` | **excluded**, class `env`, decided by running node first |
| platform-specific skips (`parallel.status`) | honoured by its status files | partly re-expressed in `config.jsonc` | not carried over | **excluded**, class `platform-skip`, from `parallel.status` |
| pseudo-tty, addons, C++/node-api, WPT | separate sections | `IGNORED_TEST_DIRS` | not vendored | not in `test/parallel` |

The reasoning behind the first row is the one worth stating: a test that calls `internalBinding('fs')` is
asserting on Node's private C++ surface. No alternative runtime can pass it without re-implementing
Node's internal ABI, and neither competitor tries. Keeping them in the denominator would make every
number a measurement of something nobody is attempting.

---

## 6. The three decisions

**D1 — one included set, decided once, by node — not a per-runtime expectation file.**
Deno keeps `config.jsonc` and Bun keeps `fails.txt`: both are lists of what *that runtime* is expected to
do, edited when the runtime improves, and both make the denominator a moving target. K1 asks for four
runtimes on the *same* set, so the set is decided before any of them runs: static classification
(`requires-internals`, `platform-skip`) plus node's own pass, which produces the `env` exclusions.
Sources: https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/README.md ·
https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/.gitignore ·
brief §5.2 T2/T4.

**D2 — reproduce Node's own invocation, not an approximation of it.**
argv is `binary + // Flags: words + absolute test path`; cwd is the checkout root; stdout/stderr go to
temp files; the environment loses `NODE_OPTIONS`/`NODE_PATH`/`NODE_REPL_EXTERNAL_MODULE` and gains
`NODE_SKIP_FLAG_CHECK=true`, `TEST_PARALLEL=1` and a per-slot `TEST_THREAD_ID`; pass is exit code 0, a
timeout is a failure. Every one of those is a line of `tools/test.py` or `test/testpy/__init__.py`, and
each of them, if skipped, moves the number: without `NODE_SKIP_FLAG_CHECK` the harness re-checks the
flags and aborts; without `TEST_PARALLEL` two concurrent tests take the same fixed port; without
`TEST_THREAD_ID` they share one temp directory.
Source: https://raw.githubusercontent.com/nodejs/node/v22.23.2/tools/test.py.

**D3 — a runtime that has a test subcommand gets it for `node:test` files, and only for those.**
`deno run` on a node:test file executes nothing and exits 0 (a false pass), and `bun <file>` refuses
outright. Both competitors solve it in their runner (`TEST_ARGS` on `uses_node_test_module`), and the
same split is applied here per runtime: deno `test -A --no-check`, bun `test`, node and aetox run the
file directly. A runtime with no entry runs node:test files like everything else.
Sources: https://raw.githubusercontent.com/denoland/deno/main/tests/node_compat/mod.rs ·
https://raw.githubusercontent.com/oven-sh/bun/main/test/js/node/test/parallel/CLAUDE.md ·
measured, `.aetox-rt/overnight/T/*.log`.

---

## 7. Where the evidence changed the code

The Go code was pre-written. Three things in it did not survive contact with the sources above:

1. **`$system` was `windows`.** `Platform()` returned `runtime.GOOS`, so every `[$system==win32]`
   section in `parallel.status` evaluated false and its `SKIP`s would have been run. Fixed to Node's
   `GuessOS()` vocabulary (`win32`, `macos`). After the fix, 7 tests are `platform-skip` on this machine
   — exactly the seven rules under `[$system==win32]`.
2. **`parseOr` mutated the shared `condTrue` map.** `for k := range p.parseAnd() { left[k] = … }`
   writes into `left`, and `left` is `condTrue` whenever the left side of a `||` mentions `true`. One
   such header would have added its words to every later `true` section. Fixed by merging into a fresh
   map. (No header in v22.23.2 actually contains `true || …`, so this was a latent bug, not a live one
   — it is fixed because the next Node version will have new conditions.)
3. **Bun's `node:test` prefix was an assumption; it is now measured.** `BunSpec` carried
   `NodeTestPrefix: ["test"]` on the strength of Bun's documented behaviour. Direct measurement on 1.4.5
   confirms the split is required (`bun <file>` → *"Cannot use test outside of the test runner"*) and
   adds the detail that the argument must be absolute — Bun filters over scanned files, so a relative
   path under a dot-directory matches nothing.

4. **`NODE_TEST_KNOWN_GLOBALS=0` was missing, and it dwarfed everything else.** The first full
   baseline (`baseline-attempt1-globalsbug.log`) read aetox 1.2%, bun **2.5%**, deno **0.2%**. Bun's
   largest cluster was `AssertionError: Unexpected global(s) found: addEventListener, alert, …, Bun,
   File, process, Blob, …` (2,443 tests) — that is `test/common/index.js`'s `leakedGlobals()` guard,
   which at process exit compares `globalThis` against a snapshot taken at startup and fails on
   anything new. Every alternative runtime adds globals of its own, so with the guard on the suite
   measures "does this runtime have exactly Node's globals" and nothing else. The guard is switched
   off by `NODE_TEST_KNOWN_GLOBALS=0`, which is precisely what Deno's runner sets
   (`tests/node_compat/mod.rs`, `debugging_command_text`: `NODE_TEST_KNOWN_GLOBALS=0
   NODE_SKIP_FLAG_CHECK=1 NODE_OPTIONS='…'`). Added to the child environment for all four runtimes, so
   the treatment is uniform. Bun on one module (`test-path-*`, 16 tests) went 0/16 → 9/16.

5. **Cluster keys were code frames.** Bun prints a source frame before the error, so the first stderr
   line — what the cluster key was built from — was `360 |   }` for 2,443 tests. `firstErrorLine` now
   prefers the first line that names an error (`Uncaught …`, `XxxError`, `error:`, `ERR_*`) and falls
   back to the first line.

Two smaller corrections: `Status.Reason` now records only the rule that actually decided something (a
later `PASS, FLAKY` line was overwriting the `SKIP` that made the difference), and `discover` no longer
counts a flag's *value* as a flag (`--require ./test/fixtures/x.js` was contributing
`./test/fixtures/…` to the census).

---

## 8. Limits of this instrument

- **One window, one machine.** Counts are timings-independent; wall times are not — a cargo build was
  running in the same checkout the whole night.
- **The Deno column is not comparable to deno.com's 76.4%.** Deno vendors its own copy of the suite
  (`tests/node_compat/runner/suite`, a submodule of `github.com/denoland/node_test`, per that
  directory's README), while this runner uses the stock v22.23.2 files. On a stock file, `deno run`
  treats a bare `.js` as ESM and `require` is undefined; Node's repository has **no root
  `package.json`** (`git -C .aetox-rt/node-src show HEAD:package.json` → *does not exist*), so Node's
  own default for those files is CommonJS. Deno's published number therefore measures Deno against a
  suite Deno controls; the number here measures the same files Deno would be handed in the wild. Both
  are true; they are not the same claim.
- **No flaky retry.** Node marks five parallel tests `PASS, FLAKY` and retries; this runner runs each
  test once. A flaky test can therefore flake into the failure column. It cannot leave the floor
  silently, because the gate re-runs it.
- **No `// Env:` handling.** v22.23.2's `SimpleTestCase.GetCommand` does not implement it either, and
  `test/common/index.js` only parses `// Flags:`; the marker appears in the suite but nothing in
  `test/parallel` relies on it at this tag.
- **`.mjs` and `.js` only** — as Node's own `LS_RE`, which is also why `.cjs` changes nothing.
- **Aetox runs with `-A`**, all permissions, the way Deno's runner does (`RUN_ARGS` = `run -A`): this run
  measures compatibility, not the permission model. Until lane S landed `-A` the grants were spelled out
  (`--allow-fs=<checkout>`, `--allow-fs=<tmp>`, `--allow-net=127.0.0.1`, `--allow-net=localhost`,
  `--allow-env=*`, `--allow-run=*`); `-A` is a superset, so nothing that passed under the narrow set can
  fail for want of a grant. The report names the binary and its sha256.
