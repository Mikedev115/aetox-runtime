# ADR 0001 — The runtime owns the toolchain

- Status: accepted
- Date: 2026-12-06
- Deciders: mike, main assistant
- Supersedes: nothing; extends `docs/SPEC.md` §3 with the decisions taken while
  planning R2.

## Context

The harness builds its desktop frontend with `vite build` (`desktop/frontend/package.json:8`)
and runs it under `wails build` (`desktop/wails.json:7`), so Node is installed on
every machine that builds or tests Aetox. Measured on this machine, the test side
alone costs 32 forks and 6.1 GB (`desktop/frontend/vite.config.ts:93-97`).

`docs/SPEC.md:95-101` fixes the phases; R2 is "dev server + build in Go (esbuild +
runtime for Svelte)" and its finish line is a `.exe` built with no Node installed.

The question this ADR settles is which parts of that toolchain are ours to write
and which must stay third-party JavaScript.

## Decision

1. **The machinery is ours, in Go and Rust.** The bundler (`internal/bundle`),
   the dev server and its HMR, the test runner, the file watcher, the module
   resolver, the CSS/asset pipeline and the process sandbox are written by us.
   The bundler uses `github.com/evanw/esbuild` as a **Go library**, which is what
   `docs/SPEC.md:39-41` already requires; esbuild is a parser and linker, not a
   Node program.
2. **Exactly three things stay third-party JavaScript, and run inside our V8
   host.** The `svelte` compiler (its semantics are the product), the TypeScript
   6.0 compiler API (a type checker cannot be rewritten), and nothing else. The
   DOM is not JavaScript at all — see 3.
3. **DOM tests run in a real browser over CDP, not in jsdom.** The runner is Go
   and drives Edge/WebView2; 372 of the 559 harness test files need a DOM
   (`docs/SPEC.md:105`) and the layout assertions in them are only real in a
   browser. jsdom stays uninstalled.
4. **Order of the phases: build → test → dev → check.** The build path proves
   itself by producing the same `dist` the harness uses today and an `.exe` with
   Node removed; the other three follow in that order.
5. **`child_process` exists only behind the `run` grant**, per job and per
   process, in the same shape as `fs` and `net` (`docs/SPEC.md:61-65`). Nothing
   spawns without a named permission.
6. **Speed, RAM and security are all must-wins, not trade-offs.** The measured
   target is the harness suite in ≤1 GB where vitest needs 6.1 GB, a build not
   slower than vite's, and an OS-level boundary (namespaces/seccomp on Linux,
   Job Object on Windows) for anything that runs model-written code.

TypeScript 7 (the Go-native compiler) is **not** used for `.svelte` files: it
shipped without a programmatic API, and Microsoft's own announcement says Svelte,
Vue and Angular workflows cannot use it until 7.1 (devblogs.microsoft.com,
"Announcing TypeScript 7.0"). We keep TS 6.0's API for now and revisit at 7.1.

## Consequences

- `go.mod` gains one dependency, `github.com/evanw/esbuild`. It is allowed by
  `docs/SPEC.md:39-41` and does not put Node back on the machine.
- The harness's `vite.config.ts` plugins (`test-mocks`, `katex-woff2-only`,
  `wailsjs-watcher`) are ported to our bundler as Go plugins, one per hook; the
  file itself is retired only when the build path is proven (`wails.json:7` is
  the last line changed, and it reverts in one line).
- `@testing-library/svelte` keeps working because it is DOM-API code and runs
  inside the page; `node:fs` in a test needs a small bridge to the runner.
- The svelte compiler runs as an ordinary v0 job: `internal/bundle/transform.mjs`
  ships inside `aetox-rt`, one batch of components per job, and the protocol
  itself is unchanged.

## Evidence read for this decision

- `desktop/frontend/package.json:7-13` — dev/build/check/test scripts; `:15-30`
  the dependency set (vite 7, vitest 4, svelte 5.55, jsdom 29, svelte-check 4).
- `desktop/frontend/vite.config.ts` — two HTML entries (`:118-125`), plugin hooks
  (`:25-91`), katex font rewrite (`:42-49`), jsdom test environment (`:129-139`),
  the 32-fork/6.1 GB note (`:93-97`).
- `desktop/frontend/svelte.config.js:1-7` — `sveltePreprocess()` with no options;
  no `<style lang=` anywhere in `desktop/frontend/src`, so no SCSS.
- `desktop/frontend/src/lib/monacoSetup.ts:6-10` — five `?worker` imports;
  `src/lib/editor/textmate.ts:112` — `?url`; `src/lib/mascot/bake.ts:29` and
  `src/lib/office/frames.ts:24` — `?raw`; `src/lib/fileMarks.ts:7` and
  `src/lib/agentGallery.ts:217` — `import.meta.glob` eager and lazy.
- `desktop/wails.json:7` — `frontend:build` is `npm run build` today.
- `D:\Aetox\aetox\desktop\frontend\dist` — the entry set the build must keep:
  `index.html`, `office.html`, `assets/`, `favicon.ico`, `math-preview.body.html`,
  `mobile/`, `notices/`.
- `verify/check.sh` on 2026-12-06 — F1–F13 PASS, 13/13.
