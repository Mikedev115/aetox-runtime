# In-host DOM (Wave 2, Track B) — happy-dom inside the host, no browser process

2026-12-13 · worktree `D:\Aetox\wt-track-b` (branch `track-b`, merge main @ 07a9202) ·
project under test `D:\Aetox\Aetox\desktop\frontend` · same machine as Gate 1

The goal: a DOM test file gets its page from a library inside the V8 host instead of from an
Edge page, so browser RAM is zero and the DOM stops being the thing that costs a navigation.
Everything below is measured, not projected, except where it says projected.

## 1. Spike — can the host load a DOM library at all?

`happy-dom@21.0.4` was fetched from the registry (`npm pack`, so the machine has network) and
installed into the runtime's own store, `%LOCALAPPDATA%\aetox-rt\dom\node_modules` — a
runtime-provided library, so no project has to be changed to run its tests.

One Node API was missing and stopped the whole library:

| what | where | why it stops happy-dom |
|---|---|---|
| `stream/web` as a builtin specifier | `rust/src/loader.rs:29` (added), `rust/src/js/node/subpaths.js:112-150` (added) | `happy-dom/lib/file/Blob.js` imports `ReadableStream` from it **at module scope**, so the error is `Cannot find module 'stream/web'` and nothing loads |

`stream/web` is the module form of the WHATWG streams the prelude already defines as globals
(`G.ReadableStream`, `G.WritableStream`, `G.TransformStream`, the two queuing strategies), so the
module is a view over them, not a second implementation: it exports the classes the prelude
actually has, and a class this runtime does not ship stays absent rather than a stub.

After that, the ten-line spike (`aetox-rt run`) passes:

| library | import | window boot | RSS after boot | lib size | tree with deps |
|---|---|---|---|---|---|
| happy-dom 21.0.4 | **212-411 ms** | **6-11 ms** | **44 MB** | 6.20 MB | 11.95 MB |
| jsdom 29.1.1 (the project's own, offline) | 1118-2498 ms | 70-93 ms | 85 MB | 6.67 MB | ~13 MB (pnpm) |

happy-dom is the one chosen: 3-6× cheaper to import, half the resident set, same size. jsdom
also hung past a 30 s job timeout on its first cold run and succeeded on the second — a CJS
graph that big is a worse fit for a fresh isolate per file.

## 2. What changed

| file | what |
|---|---|
| `internal/tests/dom.mjs` (new, 130 lines) | installs a page on `globalThis` from a library that exports `Window`, then closes it. The rule is vitest's own (`@vitest/environments`, `populateGlobal`): `window`/`self`/`top`/`parent` **are** the global object; every own name of the window is reachable bare (536 of them); a name both sides define (`Event`, `URL`, `fetch`, `Blob`) resolves to the window's so `instanceof` holds; an assigned name goes to an override map, because half a window's surface is a getter with no setter and `vi.stubGlobal('navigator', …)` would throw inside the assignment. Console, process, Buffer and the **timers** stay the host's: a library's timers are its own task manager, and this host asks for the report when the module graph settles. |
| `internal/tests/runner.mjs:26-40, 74-86` | `--dom=<spec>` installs the page **before** the module graph is imported (a component reads `document` while it is evaluated); the report carries `dom: {library, ms, globals}`; after printing, the page is closed and the job exits — without that, a library's leftover timers held the job for 10-30 s each. |
| `internal/tests/tests.go:23, 80, 99-104, 111, 160-236, 547-660` | the installer is embedded and written beside the driver; `SuiteOptions{Dom, DomRoot, HeapMB}`; `RunFileDOM`/`RunBundledDOM` take the per-file decision; `run()` appends `--dom=`; `DOMLibrary()` finds the library (AETOX_DOM_MODULE → project node_modules → project store → runtime store) and names the command that installs one when it finds none. |
| `cmd/aetox-rt/main.go:448, 506-517, 592-604, 648-657, 725-740, 767-820, 953` | `--dom=host` (a page inside the host, no browser at all) and `--dom=hybrid` (host first, the page only for a file the host could not carry). The environment is decided by the same rule Wave 1 wrote (`tests.NeedsDOMFor` / `ProjectEnvironment`: docblock → project → import scan), and `globals: true` is untouched. A browser is started only when some file will actually use one. `AETOX_BATCH_CHUNK` moves the esbuild chunk size. |
| `internal/runner/discover.go:97-101` | `TestResult.Via` — `"browser"` for a hybrid fallback, `"host"` for a hybrid run in place; empty (and omitted) otherwise. |

`--dom=auto|always|never` keep their behaviour: the browser route still works and was measured
throughout (see §4).

## 3. Subset 30 × 3 (`--workers=4`, `--dom=host`)

| run | passed | wall | CLI peak | host peak (one process) | total peak | Edge processes started |
|---|---|---|---|---|---|---|
| 1 | 15/30 | 56.4 s | 864 MB | 462 MB | 1630 MB | **0** |
| 2 | 15/30 | 42.9 s | 958 MB | 462 MB | 1664 MB | **0** |
| 3 | 15/30 | 40.6 s | 1004 MB | 461 MB | 2015 MB | **0** |

Per-file verdicts are **identical in all three runs** (0 of 30 differ). Run 1 is 14 s slower:
the svelte component cache is warm in all three, so that is the machine, not the code.

Browser baseline on the same 30 files, same workers, measured for this note:

| route | passed | wall | CLI peak | browser |
|---|---|---|---|---|
| `--dom=auto` (Edge) | 14/30 | 52.4 s | 948 MB | one Edge, 4 pages |
| `--dom=host` | **15/30** | **40.6-42.9 s** | 1004 MB | **none** |

**50 % and 15/30, below the 85 % bar, so the full 584 was not run** (the brief's condition).
Against the browser the in-host route is +1 file and 20 % faster on the same files; it does not
reach 26/30.

### The RAM target is not met, and the DOM is not what breaks it

| phase | CLI | host | total |
|---|---|---|---|
| bundling (0-3.4 s), `AETOX_BATCH_CHUNK=64` | 1063 MB | — | 1063 MB |
| bundling, `AETOX_BATCH_CHUNK=4` | **490 MB** | — | — |
| running, 4 workers | 608 MB | 4 × 44-462 MB | ~1550-2015 MB |

The CLI's in-process esbuild is the bundling peak, and a smaller chunk is free: chunk 4 against
chunk 64 on these 30 files is 490 MB against 1063 MB at the **same wall time** (41.0 s against
40.2 s). The runtime's own hosts grow to ~460 MB each over 7-8 files, ~57 MB a file, which is
happy-dom's window plus what V8 does not give back per isolate. So 350 MB total is not reachable
with this shape at 4 workers: 4 × 44 MB of library alone is 176 MB before a single test runs.
The levers, in order of what they would buy: a chunk default below 64 (measured, free), fewer
workers, and recycling a worker host every N files so the per-isolate growth has a ceiling.

## 4. What the 15 failures are

Grouped by cause, from the messages the run printed — not by guess:

| cause | files | what |
|---|---|---|
| `vi.resetModules` | 2 | avatarSettings, providerPins — the runtime evaluates a file's module graph once; the shim says so instead of pretending |
| automock is not a spy | 2 | workbenchStart (`mockClear`), connectionsPage (`getMockImplementation`) — `vi.mock(spec)` without a factory hands back a plain object |
| `navigator` missing in a `@vitest-environment node` file | 1 | audioDevices — Node ≥ 21 has a global `navigator`; this host does not |
| fake timers do not fake `setInterval` | 1 | gitPane — `vi.useFakeTimers()` swaps `setTimeout` only, so a component's interval never fires |
| `killed (heap)` | 2 | Settings, capabilityRoom — Settings still dies at `--max-heap=768MB`, so this is not the cap |
| `killed (timeout)` | 1 | externalAdapters |
| CSS not applied | 1 | lifePanes — `expected "block" to be "none"`: a class-driven rule from a stylesheet that a library without layout never applies |
| DOM async/event ordering | 5 | devServerCard (a settle that never came), Chat.tools (markdown in the live block), studioBrowser (image src null), Companion (false to be true), terminalRendering (write callback) — five different mechanisms, none of them one missing API |

So the top gaps are **not** the library: 6 files are the shim/runtime surface (resetModules,
automock, navigator, setInterval), 3 are the runtime's own limits, and 6 are DOM behaviour that a
page gives for free. No file in this subset fails on a missing DOM API. Measured against the
installed library, every name a DOM test reaches for is there: `document`, `navigator`,
`localStorage`, `Element`, `HTMLElement`, `Node`, `getComputedStyle`, `matchMedia`,
`ResizeObserver`, `IntersectionObserver`, `requestAnimationFrame`, `CustomEvent`,
`MutationObserver`, `CSSStyleSheet`, `ClipboardEvent`, `DataTransfer`, `Element.prototype.animate`,
`Element.prototype.getAnimations`, `DOMParser`, `XMLHttpRequest`.

What it does not have is **layout**, and that is a behaviour, not a name:
`el.getBoundingClientRect()` answers `0x0`, and `getComputedStyle(div).display` answers `block`
for a div whatever class a stylesheet gave it (the stylesheet is not in the document to begin
with — the bundle turns CSS into files). A test that asserts a measured size, or a `display`
that a class sets, will differ from the page. Neither of the subset's 15 failures is that shape
today, and one file (lifePanes) is the CSS half of it.

## 5. Hybrid

On this subset, with `--dom=hybrid`:

| | files | wall | Edge | RAM |
|---|---|---|---|---|
| in-host | 15/30 | 40.6-42.9 s | 0 | ~1.6-2.0 GB |
| browser | 14/30 | 52.4 s | 1 browser, 4 pages | ~0.95 GB CLI + Edge |
| **hybrid** | **15/30** | **≈ in-host** | **0** | **≈ in-host** |

**Files that pass in the browser and not in the host: none.** The one file that passes only
in-host is `src\test\sheetPreview.test.ts` (the browser fails it inside `ClipboardEvent` /
`DataTransfer`). So the fallback list on this subset is empty, and hybrid is not worth its double
work here: it costs a DOM install before every fallback, and buys nothing.

For the full 584 the list cannot be named: it needs the full run, which the 50 % bar did not
justify. What the subset does say is that the fallback set is not a class of file (it is not
"the ones that touch CSS"), so a first full run would have to write it down file by file.

## 6. What this leaves

1. The four shim/runtime gaps are 6 files and are the cheapest 12 points of pass rate:
   `navigator` as a Node global, `setInterval` in fake timers, automock returning a spy,
   `vi.resetModules`.
2. `chunk` default: measured free at 4 (490 MB against 1063 MB, same wall). It is a knob today
   (`AETOX_BATCH_CHUNK`) so the F-tests' numbers do not move under them.
3. 350 MB total needs a decision this track cannot make alone: a smaller bundle chunk, fewer
   workers, or host recycling. The library itself costs ~44 MB a file.
