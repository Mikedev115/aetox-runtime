# The six vitest APIs the Aetox suite calls, read from vitest's own source

2026-12-12 · read on `vitest 4.1.12` as installed in `D:\Aetox\Aetox\desktop\frontend\node_modules`
(pnpm store) · nothing here is inferred from documentation; every line was opened.

The runtime's shim is `rust/src/js/vitest.js`. Its `vi.clearAllMocks` and `vi.resetAllMocks` are
`() => {}` today, and four calls the suite makes are absent. This note records what the real thing
does, so the shim is written to match rather than to a guess.

## 1. `isMockFunction` and the registry

`@vitest/spy/dist/index.js`

| line | what it does |
|---|---|
| 1-2 | `isMockFunction(fn)` is `typeof fn === 'function' && '_isMockFunction' in fn && fn._isMockFunction === true` |
| 36-37 | every mock is added to `REGISTERED_MOCKS` and carries `_isMockFunction = true` |

So the test is a flag on the function, not a brand or a prototype check, and the registry is what
`clearAllMocks` and friends walk.

## 2. `clearAllMocks`, `resetAllMocks`, `restoreAllMocks`

| line | what it does |
|---|---|
| 473-474 | `clearAllMocks()` → `REGISTERED_MOCKS.forEach((mock) => mock.mockClear())` |
| 476-477 | `resetAllMocks()` → `REGISTERED_MOCKS.forEach((mock) => mock.mockReset())` |
| 467-471 | `restoreAllMocks()` walks the same set calling `mockRestore()` |

And what each mock's own method clears (`:142-161`):

| method | clears |
|---|---|
| `mockClear` | `calls`, `contexts`, `instances`, `invocationCallOrder`, `results`, `settledResults` — six arrays, all of them |
| `mockReset` | `mockClear()`, then the implementation, the mock name and `onceMockImplementations` |
| `mockRestore` | `mockReset()`, then the saved original is put back |

**Two things this table alone gets wrong, found by running the real thing.** A `vi.fn(() => 7)`
answers **7 again** after `resetAllMocks()` — the implementation it was built with survives, which is
what `resetToMockImplementation` decides at `:11,151-157`. And `vi.restoreAllMocks()` is **not**
`mockRestore` on each mock: it walks `MOCK_RESTORE` (`:12-14`, `:467-472`), runs each restore callback
and clears that set, so a spy it restored **keeps its call history**.

The runtime's spy keeps two of those six (`calls`, `results`), so `mockClear` there is already the
right shape; what is missing is that nothing walks a registry, and `mockReset` re-installs the
*original* implementation rather than clearing it — a difference that shows up the moment a test
resets a `vi.fn(impl)` and calls it again.

## 3. `advanceTimersByTimeAsync`

`vitest/dist/chunks/test.DNmyFkvJ.js`

| line | what it does |
|---|---|
| 3270-3271 | `advanceTimersByTime(ms)` → `this._clock.tick(ms)` — synchronous |
| 3273-3275 | `advanceTimersByTimeAsync(ms)` → `await this._clock.tickAsync(ms)` |
| 2541-2553 | `tickAsync` does **not** tick inline: it schedules `doTick(value, true, …)` on `originalSetTimeout`, the real macrotask timer saved before the clock was faked |

That scheduling is the whole difference: each fake timer's callback gets a real turn of the event
loop after it, so a `await` inside the callback settles before the next timer fires. A synchronous
loop (which is what the runtime has today) runs every callback in one turn and a promise-based
handler never gets to resume.

## 4. `setSystemTime`

| line | what it does |
|---|---|
| 2734 | `clock.setSystemTime(systemTime)` sets the clock's `now` to a number or a `Date` |
| 3316-3322 | vitest's wrapper: when time is faked the clock moves; **otherwise it fakes `Date` alone** (`mockDate`) — measured, `Date.now()` answers the fixed date with real timers still installed. My first reading of `:3316-3318` stopped one line early and said "no-op". |

## 5. `useFakeTimers` — what is faked

| line | what it does |
|---|---|
| 3292-3301 | installs the clock with every timer it knows **except** `nextTick` and `queueMicrotask`, which stay real |

The runtime's `installFakeTimers` swaps `setTimeout`, `clearTimeout` and `Date.now` only; `setInterval`
and `setImmediate` are not faked, so a test that uses one is running real time while it believes it
is not.

## 6. `importActual`

`@vitest/mocker/dist/chunk-mocker.js:264,277` — `vi.mock(path, factory)` hands the factory
`() => _mocker().importActual(path, importer)`: the real module, loaded around the mock registry.
It is the escape hatch a factory uses to wrap the genuine export.

## What the shim has to do, in the order the suite needs it

1. `mockClear`/`mockReset`/`mockRestore` per the table in §2, with a `REGISTERED_MOCKS` set.
2. `clearAllMocks`/`resetAllMocks`/`restoreAllMocks` walk that set — today's no-ops are the one
   defect that can make a passing test a lie.
3. `isMockFunction` = the `_isMockFunction` flag.
4. `advanceTimersByTimeAsync` = the same loop as `advanceTimers`, with a real macrotask awaited after
   each callback (§3).
5. `setSystemTime` = write the clock's `now` when faking, no-op otherwise (§4).
6. `importActual` = a dynamic import that does not consult the mock registry (§6).

Not in this list, and deliberately: `resetModules` (the runtime evaluates a file's module graph once
and says so), `toMatchSnapshot` (no snapshot support yet), and faking `setInterval`/`setImmediate`
(a behaviour change to the timer install, worth its own measurement).
