# ADR 0003 — A DOM test runs in a real browser page

- Status: accepted
- Date: 2026-12-07
- Deciders: mike, main assistant
- Extends `docs/adr/0001-runtime-owns-toolchain.md` §3 into the test runner.

## Context

`docs/SPEC.md` §5 (R3) finishes on "all 559 files pass". The harness has 563
`*.test.ts` today, and 312 of them import `@testing-library/svelte`: element
trees, attributes, events and layout are the assertions themselves
(`toHaveAttribute` 39, `toBeDisabled` 32, `toBeInTheDocument` 22,
`toHaveTextContent` 19).

ADR 0001 §3 already refused jsdom ("the layout assertions in them are only real
in a browser"), so the DOM half has to run where a real engine is.

Measured 2026-12-07 with `aetox-rt test` in host mode, 40 non-DOM files:
19 passed, 21 failed — 18 of those with `document is not defined`,
`window is not defined` or `localStorage is not defined`. The runtime's own
globals are in the host process, which has no document and never will.

## Decision

1. **A test that needs DOM runs inside a real browser page.** The Go runner
   starts Edge (or Chromium) headless, serves the test bundle over loopback,
   and reads the result back over CDP. The test code and the runtime's `vitest`
   shim execute in the page; the runtime host is not in that path.
2. **Not proxied.** A DOM handed to the host over CDP would pay a round-trip
   per property, and `instanceof HTMLElement`, element identity and layout
   cannot be carried across a process boundary faithfully. The page is the
   environment or the assertions are not the ones the harness wrote.
3. **One target, one navigation per file.** A navigation gives a fresh realm,
   so module state cannot leak between files; the page is reused so the browser
   start-up (measured ~300 ms) is paid once per run, not per file.
4. **The browser is discovered like the host**: `AETOX_BROWSER`, then the
   registry-launched Edge, then Chrome on PATH. A machine without one says so
   and the DOM files are reported as skipped, never as passed.
5. **`node:*` does not exist in a page.** A browser test that reads the disk
   goes through the runner's loopback bridge, restricted to the project root
   (the 32 files that use `node:fs` in the test corpus).
6. **Selection**: `--dom=auto` (default) sends a file to the browser when it
   imports `@testing-library/svelte`; `always` forces it, `never` keeps the
   host path. `auto` is the one that can be wrong without saying so — a file
   that touches `document` without the import needs `always` or a named
   failure, and the report keeps the two classes apart.

## Consequences

- The DOM half needs a browser installed. Windows always has Edge; a Linux CI
  needs chromium in the image, and the run says which browser it used.
- `vi.mock` still resolves at the host loader for host-mode tests; in the page,
  mocking is the page's own module graph — the same rule, implemented once per
  side (ticket 5 covers the host side).
- The suite's wall time grows by the browser start-up once, not per file, so
  the 559-file finish line stays a test-runner number and not a browser number.

## Evidence read for this decision

- `desktop/frontend/src/test` — 563 `*.test.ts`; 312 import
  `@testing-library/svelte`; 26 use `vi.mock`; 32 import `node:fs`.
- Measured 2026-12-07: 40 files through the host path, 19 pass, 21 fail, 18 of
  the failures naming a DOM global (`verify/harness-tests.ps1`, chunk logs).
- `docs/RUN-02.md` §5 — the per-file budget this path must not break.
