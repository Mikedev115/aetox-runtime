# vite build and dev server on aetox-rt

## The ask

> ไปศึกษาคู่แข่งมาแล้วเตรียมทำจุดนี้ของเรา — `vite build` ของ frontend จริง host ตายเงียบ ไม่มี stack; HMR ไม่เกิด; งาน vite ทั้งก้อนยังไม่คอมมิต; คอขวดคือ runner ~15 ms/ไฟล์ และยังไม่มี crypto.createHash, worker_threads, vm, http2, dgram

In code: a `vite build` of `D:/Aetox/Aetox/desktop/frontend` finishes and produces the same output Node does, a `vite dev` serves the app and applies an edit without a reload, and the Node builtins that gap are closed rather than guessed at.

## Done

- `bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* --allow-native=D:\Aetox\Aetox\desktop\frontend\node_modules --max-heap=4096 --timeout=600s <frontend>/node_modules/vite/bin/vite.js build` exits 0 and writes `dist/`.
- That `dist/` is byte-identical to the one `node` produces from the same tree (`verify/vite-dist.ps1`, sha256 per file, exit 0).
- Wall clock is not slower than Node's on the same machine with the same caches cleared, median of 3.
- `vite dev` on 5198 answers 200 for the page, and editing a `.svelte` and a `.css` updates the page in the browser without a reload (screenshots before/after).
- `pwsh verify/vite.ps1 -Build` green, including `verify/node-surface.ps1`.

## Out of scope

- The app itself (`D:\Aetox\Aetox\desktop\frontend`): no change to its source, config or dependencies. It is the subject, not the workspace.
- Committing or releasing: the owner commits. This spec ends at a green gate and a report.
- `worker_threads`, `http2` and `vm` beyond what the two targets need — they are already 19/20, 7/11 and 12/10 by `verify/node-surface.ps1`, so they are measured, not assumed.

## Decided already, and still open

- Decided by the owner (2026-12-08): do the whole list, not just the build; the bar is "other vite builds' standard, and we are faster or better"; do not commit.
- Decided here: the stack on a stopped job hangs off the existing `--timeout`, not a second `--watchdog` flag, because `limits` already crosses the CLI/host boundary.
- Open: how far `dist` determinism actually holds. Not tried yet.

## What must not move

- `job.killed` / `job.error` / `job.result` event shapes on stdout: `internal/runner` and the Go tests parse them.
- stderr is for humans (the stack dump); stdout stays parseable JSON.
- `--allow-*` grants and the `--timeout`/`--max-heap` flags keep their current names and meaning.
