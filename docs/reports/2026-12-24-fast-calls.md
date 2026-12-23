# Faster calls, and answers that were stale — 24 Dec 2026

Taken on `perf/fast-calls` (the working tree after v0.3.3, `bin\aetox-rt.exe` sha256
`41570dd57de46cc0…`), MIKEDEV, Windows 11, 16 logical cores, node v22.23.2.

## The numbers

`node verify/bench/mcp-calls.mjs --rounds=5 --calls=30 --think=10 --old=<v0.3.3 aetox-rt.exe>`.
All sessions are open at once and take turns call by call, 10 ms apart, so what else the
machine does falls on all of them. Every counted call ran. Milliseconds; memory is the tree's.

| | v0.3.3 | now | | node `import()` |
|---|---|---|---|---|
| **First call of a session** | 23.4 | **2.4** | **9.8× faster** | 4.0 |
| First call, importing zod | 47.6 | **12.0** | 4.0× faster | **4.7** |
| A small call, p50 | 0.96 | **0.84** | 1.14× faster | 1.16 |
| A call that imports zod, p50 | 1.67 | **1.58** | 1.06× faster | 1.81 |
| `--clean`, a small call | 3.63 | **1.48** | 2.5× faster | has no such mode; `vm` 1.68 |
| `--clean`, importing zod | 26.74 | **9.07** | 2.9× faster | `vm` 39.67 |
| Memory of a session after its calls | 27.9 MB | **23.3 MB** | 17% less | 55.7 MB |
| Memory of a session that never called | **5.4 MB** | 20.2 MB | 15 MB more | |

`aetox-rt run` of `fixtures/audit/ai-smoke.mjs`, which loads five AI packages, about 750
modules; eight runs each, taking turns, medians of the last seven, twice:

| | v0.3.3 | now | bun 1.4.5 | node |
|---|---|---|---|---|
| **AI SDK smoke** | 310 · 319 ms | **186 · 187 ms** | 228 · 262 ms | 474 · 543 ms |

bun won this row until now (`docs/ARENA.md` K8, 1.35× and 1.38×).

node still wins the first call that brings packages with it.

**On the v0.3.4 release build**, the same command later that day: first call 22.6 → **2.3**, small
call 0.97 → **0.81** (node 1.12), zod 1.53 → **1.45** (node 1.63), `--clean` 3.49 → **1.43**, with zod
22.40 → **7.72** (`vm` 34.05), 27.8 → **23.3** MB. `verify/ai-smoke.ps1`, twice: **170 · 179 ms**, bun
225 · 226, node 468 · 466.

## What made the difference

- **The host starts with the session**, beside the client's handshake, and builds the isolate
  the first call will use. It used to start on the first call. That is also the 15 MB.
- **The warm pool is used.** It was filled with 512 MB isolates and every call asked for a 64 MB
  one, so it never served any. It now holds three of the right size, context made.
- **One file for a project's packages** (`rust/src/modcache.rs`): the text V8 was given for each
  package file and the bytecode that text became after it ran. zod is one open in place of 96.
- **One thread keeps every job's time limit**, in place of a thread per job.
- **The filesystem is asked once per package file**, not three times, and a `package.json` is
  shared by its modules, not copied for each.

## What was stale

Found while reading the caches these numbers go through, and red on v0.3.3 (F32):

| a change between two calls | v0.3.3 answered | cases |
|---|---|---|
| `package.json` gains `"type": "module"` | as before the change, `--clean` too | R12 |
| `x.ts` replaced by `x.mjs`, imported as `./x` | an error naming the deleted file, `--clean` too | R13 |
| a package's `exports` point at another file | the old file, `--clean` too | R14 |
| a nearer copy of a package is installed | the farther one, `--clean` too | R15 |
| a package file replaced by one of the same size and time | the old file | R11 |

The fourth and fifth are what upgrading a package does. Where a specifier leads is now asked on
every call. An answer is remembered with the places it rests on, each looked at again before it is
used, and one that rests on something younger than a second is not remembered at all (R16).

## Checked

`verify/windows.ps1` 19 of 19 lines, in three parts; `verify/check.sh` on Linux 23 passed, 0 failed, 2 skipped (no browser, no
harness); `verify/mcp-session.mjs` 63 of 63 on
both; unit tests 55 of 55; node's own `test-module-*` and `test-require-*` floor 18 of 18. `verify/mcp-server.ps1` is red on `runnode.timeout` only, as
v0.3.3 is.
