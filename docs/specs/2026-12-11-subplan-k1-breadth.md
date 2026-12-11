# Sub-plan — the cheap half of the node-suite gap: flags and `fs.cp`

2026-12-11 · parent brief §7.1 (K1) · two clusters whose tests never reached the runtime's own code: a flag refused by the parser, and a function that exists only as a name · `path:line` read back in this uncommitted tree.

## What exists today

- `internal/nodesuite/flags.go:118-126` — the census: 1 of the 69 `// Flags:` names the suite uses is accepted (`--inspect`), the other 68 are rejected with `aetox-rt: run: flag provided but not defined: <flag>`, measured against `.aetox-rt/overnight/T/flags-probe.log`. `:94` is where the runner reads that set (`Accepted: aetoxFlags`).
- `cmd/aetox-rt/main.go:221-235` `common.bind` registers the run flags on Go's `flag`; `:297-312` `cmdRun` parses them and `:305-307` turns the parser's error into `aetox-rt: run: …` through `failf` (`:188`).
- `rust/src/js/prelude.js:1827-1839` — the `fs` names Node has and this runtime does not are filled with `unsupportedFn`; `cpSync` and `cp` are at `:1834`, and no other file mentions either (searched).
- `docs/reports/2026-12-10-node-suite.md:629-661` — the flag refusal is 215 tests of the 1,907 (`:629`, `:655-656`); the four biggest names are 118 of them (`:658-659`); `fs.cp` is 32 across two rows (`:649` 17 + `:652` 15); `:374-375` records that the 215 survive the loader fix.
- Floor: `verify/node-suite-floor.json:8-9` — `included` 3492, `passing` 1583. Gate: `verify/node-suite.ps1:113-114` reads the floor's `floor` array, `--only=GLOB` narrows the run (`:9`).

## The decision

Three buckets, one rule each:

- **accept-and-ignore** — the flag's only effect is a stderr line or a trace that no test's answer depends on. Accepting it is honest, and it is registered with help text saying "accepted, not used".
- **must-have-behaviour** — the flag turns something on (`--expose-gc` → `global.gc`, `--permission` → the permission model, `--experimental-vm-modules` → `vm.Module`). Accepting it without that behaviour is a lie a test can catch, so it is implemented or it stays refused.
- **refuse-with-a-reason** — the runtime will not carry it this round; the refusal names itself instead of borrowing the standard library's sentence.

`fs.cp`/`cpSync` rides with the flags because its failure has the same shape — the test dies on a name before exercising anything — and because it is the smallest cluster whose implementation is entirely local.

**The 215 is a ceiling, not a forecast.** The refusal happens in the parser (`main.go:305-307`), before the test's first line, so no test in the cluster has ever run; each of them still has to pass on its own afterwards. The report keeps the 215 as unstarted (`:374-375`) and names 118 of them as the four big flags (`:658-659`).

## Steps

### 1. The census, before any code

`docs/notes/2026-12-11-K1-flags.md`: one row per flag — name, the tests it accounts for, bucket, and the one-line reason. The rejection text is copied out of the probe log, not typed from memory (a newer Go may print it differently); the classifier matches on that string (`flags.go:120-122`).

**Pass:** 68 rows, the bucket column sums to 68, and every row's reason cites a line of the probe log.

### 2. Bucket A — accept and ignore

Registered in `common.bind` (`main.go:221-235`) and added to `aetoxFlags` (`flags.go:126`) in the same commit, so the census and the parser cannot disagree.

**Pass:** for a fixture program, `run --json` output with each such flag is byte-identical to the same run without it, and `aetoxFlags` lists exactly the flags the parser now accepts.

### 3. Bucket B — behaviour, in cost order

B1 `--expose-gc` → `global.gc` as a native that asks V8 for a full collection; B2 `--permission` → mapped onto the existing grants, allowing nothing the grant list does not and weakening no check; B3 `--experimental-vm-modules` → `vm.Module`, the largest of the three.

**Pass:** per bucket — B1: `run --expose-gc -e "typeof global.gc"` prints `function`, a forced collection runs inside a job, and the `--expose-gc` cluster (`:639`, 44) is measured before and after; B2: the `--permission` cluster (`:642`, 29) measured the same way, and a denied path still answers with the existing `denied:` code; B3: its cluster (`:645`, 24) measured the same way. A bucket not reached keeps its row in C with the reason, stated — never silently dropped.

### 4. Bucket C — refuse with a reason

A flag that would change behaviour and is not implemented prints one sentence naming itself and exits 2, in `failf`'s shape. Never accepted-and-ignored, never the standard library's text.

**Pass:** each C flag's line is unique to that flag, and the node-suite runner classifies those tests as `requires-flag-unsupported` rather than as an unexplained failure.

### 5. `fs.cp` / `cpSync`

A real implementation in a new `rust/src/js/node/fs-cp.js`, wired where the fallback table is (`prelude.js:1834`) — the entry stops being `unsupportedFn`. Options: `recursive`, `filter`, `force`, `errorOnExist`, `dereference`, `preserveTimestamps`; the error codes for the refused cases come from the tests, read, not guessed.

**Pass:** `pwsh -File verify/node-suite.ps1 --only=test-fs-cp-*` before and after, same machine and session, both quoted from the log; a fixture copies a tree with a symlink, a `filter`, and an existing destination under `errorOnExist: true` → the named error.

### 6. The floor

Raise `verify/node-suite-floor.json` to the passing count the same run reports (`:9` today), and record the subset numbers that justify it.

**Pass:** `pwsh -File verify/node-suite.ps1` exits 0 on the raised floor, and the file's `passing` value is the run's own count, quoted from the log.

## Pass for the whole plan

No test in the included set fails with `flag provided but not defined` any more, `--only=test-fs-cp-*` reports the measured increase, and the floor carries the new count. Numbers other than 215, 118, 32, 3492 and 1583 are `ยังไม่วัด` until that run exists.

## Risks

| risk | why | what makes it visible |
|---|---|---|
| accept-and-ignore hiding a needed behaviour | a test can depend on a flag's effect rather than its parse | bucket A holds only flags whose effect is a stderr line or a trace; a test that moves to a new failure moves bucket |
| `--permission` weakening a check | it is the one flag here that decides access | B2 is measured against the existing `denied:` line; a weaker answer fails the step, it does not pass it |
| the ceiling read as a promise | 215 is what the parser refused | the report keeps them unstarted (`:374-375`); the lane report quotes the measured count, not 215 |
| the floor as a way to make red green | `verify/node-suite.ps1:5` allows a test to leave the floor only with a reviewed reason | every edit to the floor is one line, quoted with the log that justifies it |
| the rejection text drifting | the classifier matches the string, not the flag | counted from the probe log, re-counted after step 2 |

## What this does not cover

- `vm.Module` as a full implementation when B3 is not reached — the flag's classification is in scope, the module is not.
- The `job has waited 10.0 s with nothing settling` cluster (133, `:660`), `node:repl` (30, `:661`), and the assertion-drift families (`:634-635`, 385 tests).
- Anything outside the included set, and the bun/deno columns of the report.
