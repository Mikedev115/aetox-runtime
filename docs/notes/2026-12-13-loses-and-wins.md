# Aetox Runtime against node+vitest on the Aetox frontend — loses, wins, and the shape behind each

2026-12-13 · `D:\Aetox\Aetox\desktop\frontend`, 581 test files · same machine, same tree ·
`aetox-rt test --workers=8` against `npx vitest run`

## 1. Where this runtime loses

### 1.1 Time — 380.6 s against vitest's 299.5 s (1.27×)

**Why.** Every file pays for its own realm, and the realm is the expensive part:

| per-file step | measured |
|---|---|
| page navigation into a fresh browser context | ~0.35 s |
| the job inside the host (module load + run) | ~0.20 s |
| vitest's equivalent per file | ~0.51 s total |

The host work is already faster than vitest's per file; the page is what costs. Eight pages in one
browser do not scale linearly either: 4 workers gave 404 s, 8 gave 380 s, so the browser's own
process is the ceiling, not the worker count.

**What closes it.** Nothing small: either a realm that skips the browser (a jsdom inside the host,
which is the other route in `docs/SPEC.md` §5 — R3 was written to measure both), or fewer pages by
reusing one page across files and accepting a reset instead of a fresh navigation.

Measured and rejected: 8 separate browsers reached 323 s but cost ~5 GB of Edge processes and still
did not beat 299.5 s; one browser with 8 pages and no contexts reached 257 s and broke 16 files
(cookies are not port-scoped).

### 1.2 Correctness — 173 files failed against vitest's 38

Broken down by what the runtime printed, not by guess:

| bucket | files | why |
|---|---|---|
| `SyntaxError` in the bundle — `Unexpected token '}'` 15, `')'` 8, `Illegal return statement` 7, `Invalid or unexpected token` 6, `'='` 3, `Unexpected string` 3 | **42** | the transform emits or keeps syntax the page cannot parse; each is a small sample that has to be read, not a class of its own |
| `expect.extend is not a function` | **12** | `expect` is a plain object in the shim (`rust/src/js/vitest.js`), not the class `@vitest/expect` hands out, and jest-dom extends it |
| `vitest` does not provide an export (`onTestFinished` and two more) | **3** | the shim's export list is shorter than the module's |
| `window is not defined` / `document is not defined` | **4** | a test that expects jsdom globals but was routed to the host path, because the DOM route is chosen by scanning for `@testing-library/svelte` (`internal/tests/tests.go`), not by the project's `environment: 'jsdom'` |
| dynamic import the page cannot fetch | **2** | the bundle is served as one file; a computed `import()` has nothing to resolve against |
| assertion failures | **107** | the top buckets are app behaviour (4 + 3 + 3 + 2 + 2 named in the log); the rest is spread thin and has not been triaged |

**What closes it.** In order of files per hour: `expect.extend` and the export list (15 files, a
day's work), the 42 syntax errors (each is one file's shape), then `environment` from config (4
files), then the 107 assertions one bucket at a time.

### 1.3 Discovery — 1139 files found where 581 exist

`runner.Discover` walks into `dist/`, so the app's own built bundles (`dist/assets/*.js`) are treated
as test files. They fail as `error`, inflating the failure count and the wall clock. **Why:** the
walk skips `node_modules` only. **Closes it:** skip a build output directory the way it skips
`node_modules`.

### 1.4 A run says nothing until it ends

The CLI buffers every line; an 18-minute run and a hang look identical. **Why:** results are
collected and printed after the loop. **Closes it:** print a JSON line per file as it finishes.

## 2. The architecture, area by area

| area | what it is now |
|---|---|
| isolation | one fresh realm a file: a V8 isolate per job in host mode, a browser page per file in DOM mode |
| workers | `--workers` pools (default 4); each worker owns one host process and one page; one browser process for the whole run |
| storage isolation | each page opens in its own CDP browser context (`Target.createBrowserContext`), disposed on close |
| bundling | one esbuild pass per chunk of 64 test files (`bundle.BuildEntries`), shared import graph; files that declare `vi.mock` keep their own build, because the mock plugin answers a specifier by name for the whole build |
| setup files | a generated wrapper module per test file imports the project's setup files first (`bundle.TestEntry`), so a batched run and a single-file run are the same program |
| svelte | compiled once per component, cached on disk under `.aetox-rt/svelte-cache`, keyed by the source's mtime and size, format-versioned, atomic write, `AETOX_NO_SVELTE_CACHE=1` for a cold run |
| test API | `vitest` module implemented in `rust/src/js/vitest.js` inside the host, with `globals` and `setupFiles` read from `aetox.config.json` |
| hooks | beforeEach outermost-first, afterEach innermost-first, afterEach runs even when the test threw |

## 3. Where this runtime wins — numbers and architecture only

| number | what it measures | architecture that produces it |
|---|---|---|
| **25.3 s / 594 files / 35.0 MB** | build the frontend | multi-entry esbuild over one shared graph, `--minify` |
| **112.7 s / 360 files / 29.8 MB** | vite build, same tree (comparison) | vite + rollup + plugins |
| **4.45×** | build speed against vite | shared graph, no plugin bridge |
| **2.9 s** | one test file, warm | svelte compiled output on disk |
| **50.5 s** | one test file, cold | 148 components compiled in one job |
| **17.4×** | warm against cold, one file | disk cache keyed by mtime + size |
| **21 s vs 76 s** | 26 test files, identical results (18/8) | one esbuild pass for all entries instead of 26 |
| **3.6×** | batch against per-file bundling | `bundle.BuildEntries` |
| **0.41 / 0.33** | startup ratio aetox-rt / node (`hello.mjs`, `hello.ts`) | prelude snapshot embedded in the host, no runtime bootstrap |
| **1.18 / 1.20** | startup ratio aetox-rt / bun | same |
| **~200 ms** | module load + run of one job in the host | 252 modules, 409 cache hits, 450 misses |
| **471 MB** | eight workers' browser memory | one browser process, eight pages, context each |
| **479 MB** | peak host RSS over 581 files | 256 MB isolate budget |
| **16 / 16** | Windows gate lines | `verify/windows.ps1` |
