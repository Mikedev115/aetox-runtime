# B4: the second instance after `vi.resetModules`, built as an epoch bundle

2026-12-14 · branch `b4-epoch-bundle` (from `fc9d969`) · corpus `D:\Aetox\Aetox\desktop\frontend`
(read and run only) · proposal `docs/specs/2026-12-14-proposal-parity-and-speed.md` §6

## 0. Result

Full corpus, 592 files, `--workers=8 --dom=auto`, against the same vitest run as B1
(`.aetox-rt/tmp/window/vitest.json`):

| | B1 (`fc9d969`) | **B4** |
|---|--:|--:|
| passed / failed | 547 / 45 | **549 / 43** |
| vitest-green-we-red | 3 | **1** |
| vitest-red-we-green | 0 | **0** |
| wall | 245.3 s | **213.9 s** |

explorerViews is green. brainSources was green in this run as well: it was a
load-only failure in B1 and not a change made here. The one file left is
**Settings**, `killed (timeout)` under the full run and green alone (B1 note §0).

The 10 files that call `resetModules` are all green, both alone and in the corpus:
explorerViews, avatarSettings, machineLoadWatch, providerPins, audioDevices,
bootSplash, companionWalk, guidePresets, mathArrives, teamPickLevel.

Gate: `verify/windows.ps1` in the worktree reported WINDOWS GATE GREEN (17/17).
`go test ./internal/bundle/ ./internal/tests/` passed.

## 1. Why explorerViews needed a second instance

`explorer.svelte.ts` sits in a cycle with `workbench.svelte` and `cockpit.svelte`,
so another module's initializer calls its initializer. reset.go marks such a
module `used` and does not re-run it in place: re-running it would replace the
object the mounted components hold, which is how avatarSettings went from 1 red
test to 10. So `await import('../lib/stores/explorer.svelte')` after a reset
returned the old module, and that module had read `localStorage` before the test
wrote to it. The test got `list` where it expected `icons`.

vitest returns a **new** instance there, and the modules that imported the old
one keep it. A bundle holds one instance per module, so it cannot give this
answer on its own.

## 2. Mechanism (`internal/bundle/epoch.go`)

- A test file that mentions `resetModules` has each `import('literal')` rewritten
  to `globalThis.__aetoxEpochImport(<epoch file>, i, () => import('literal'))`.
  The rewrite skips `typeof import('x')` (a type position; bootSplash) and comment
  lines.
- The same build writes the file's **epoch bundle**,
  `.aetox-rt/tmp/epoch/epoch-<hash>.mjs`. Its entry is
  `export * as t<i> from '<spec>'` for every target. It is built with the test
  build's own options and the file's own `vi.mock`s, and it is not armed.
- The shim (`rust/src/js/vitest.js`) counts resets. With a count of 0 the inner
  `import()` runs, which returns the bundle's own instance, the same answer vitest
  gives. After a reset it runs `import(file:///…epoch…)` through the host. The
  host's `modulesReset` drops that file from its table (it is under the project's
  cwd), so each reset evaluates a new instance. Imports made between two resets
  share one instance, because the host sees a single file.
- All the targets of one file live in one epoch bundle. machineLoadWatch imports
  a component, its store and `@testing-library/svelte` after a reset, and those
  must share one Svelte runtime.

`vi.hoisted` values come from the shim's index cache, so a mock factory in the
epoch bundle hands back the same hoisted object (providerPins: `() => bridge`).

## 3. Arms: kept for now

With epoch bundles in place, the in-place re-run (reset.go arms) no longer
decides any of the 10 files. Measured with arms switched off (a temporary
`AETOX_NO_ARMS` switch, since removed):

| | arms on | arms off |
|---|--:|--:|
| 10 reset files | 10/10 | 10/10 |
| corpus vitest-green-we-red | 1 (Settings) | 1 (Settings) |
| wall | 213.9 s | 224.4 s |

Parity is identical, so this branch does not touch the arms. Removing them would
leave one mechanism, as the proposal suggests (§6.1 item 4). It would also change
what a lazy `import()` written in app code (not in the test file) returns after a
reset, and this corpus does not exercise that case. That decision gets its own
change.

## 4. Commands

```
cd D:\Aetox\Aetox\desktop\frontend
$env:AETOX_TEST_GRANT='D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile'
<bin>\aetox-rt-tools.exe test --workers=8 --dom=auto --json --include=*.test.ts src\test
node D:\Aetox\aetox-runtime\bench\parity.mjs --ours=<ndjson> --vitest=D:\Aetox\aetox-runtime\.aetox-rt\tmp\window\vitest.json
```
