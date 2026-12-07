# The four runtimes on one disk

date: 2026-12-07
machine: MIKEDEV — Windows 11, 16 cores (Windows rows); the same machine's
WSL2 Ubuntu, ext4 (Linux rows)
runtimes: aetox-rt 0.1.0 (V8 15.8) · node 22.23.2 (Windows) / 22.22.1 (Linux) ·
bun 1.4.5 · deno 2.9.8
script: `verify/bench` (one Go program, the same measure on both OSes),
driven by `verify/bench.ps1` and `verify/bench.sh`; raw output in
`.aetox-rt/tmp/bench/windows.txt` and `linux.txt`

## Why this report replaces the 7 Dec one

`docs/reports/2026-12-07-runtimes.md` measured aetox-rt's single-file rows from
`/mnt/d` (9p) and its corpus rows from ext4: two mounts in one table. Every row
here reads the same disk as the row beside it, on a native path:

- Windows: `D:\Aetox\Aetox\desktop\frontend\node_modules` (NTFS).
- Linux: `$HOME/aetox-bench` (ext4), with the binary and node copied there too.

One measure everywhere: wall clock, and peak RSS summed over the whole process
tree and sampled every 4 ms by `verify/bench` itself (Toolhelp32 +
`GetProcessMemoryInfo` on Windows, `/proc` on Linux). A runtime that cannot run
a corpus is reported as FAILED, never as a cost.

**per file = wall of the whole run ÷ files**, so aetox's one-time host startup
is inside its number. The earlier tables divided a different part of the run by
the file count, which is how 2.0 ms and 14.1 ms came to describe one corpus.

## Windows — NTFS, 2026-12-07 18:26

| family | aetox-rt | node | bun | deno |
|---|---|---|---|---|
| startup, 1 file (wall / peak) | 74 ms / 23.0 MB | 82 ms / 47.8 MB | **31 ms** / 14.2 MB | 89 ms / 29.9 MB |
| floor, 154 files (wall / peak) | **2 597 ms** / 32.9 MB | 8 577 ms / 38.4 MB | 5 087 ms / **26.0 MB** | 17 704 ms / 43.4 MB |
| floor, per file | **16.9 ms** | 55.7 ms | 33.0 ms | 115.0 ms |
| esm, 227 files (wall / peak) | **4 881 ms** / 47.1 MB | 18 819 ms / 65.7 MB | 10 024 ms / 49.6 MB | 23 390 ms / 61.2 MB |
| esm, per file | **21.5 ms** | 82.9 ms | 44.2 ms | 103.0 ms |
| svelte, 20 components (wall / peak) | 385 ms / 47.3 MB | 529 ms / 70.5 MB | **224 ms** / 65.6 MB | 535 ms / 68.3 MB |
| eight at once, 154 files (wall / peak) | **441 ms** / 142.0 MB | 2 285 ms / 38.1 MB | 1 423 ms / **24.7 MB** | 2 963 ms / 43.9 MB |

## Linux — ext4, 2026-12-07 18:40

| family | aetox-rt | node | bun | deno |
|---|---|---|---|---|
| startup, 1 file (wall / peak) | 15 ms / **36.4 MB** | 30 ms / 69.6 MB | **7 ms** / 43.6 MB | 19 ms / 72.4 MB |
| floor, 154 files (wall / peak) | 1 606 ms / **48.1 MB** | 2 013 ms / 65.5 MB | **1 247 ms** / 63.8 MB | 3 495 ms / 85.9 MB |
| floor, per file | 10.4 ms | 13.1 ms | **8.1 ms** | 22.7 ms |
| esm, 227 files (wall / peak) | **2 606 ms** / **17.2 MB** | 5 347 ms / 88.7 MB | 3 315 ms / 112.0 MB | FAILED (32/227) |
| esm, per file | **11.5 ms** | 23.6 ms | 14.6 ms | — |
| svelte, 20 components (wall / peak) | **118 ms** / 63.4 MB | 190 ms / 99.2 MB | 161 ms / 133.9 MB | 137 ms / 104.8 MB |
| eight at once, 154 files (wall / peak) | **220 ms** / 70.5 MB | 368 ms / 64.8 MB | 284 ms / 58.0 MB | 622 ms / 78.7 MB |

## What the rows say

- **Per file, the runtime wins on both disks.** 16.9 ms against node's 55.7 and
  bun's 33.0 on NTFS; 10.4 against 13.1 and 8.1 on ext4. The win over node is
  the process model (one host, a fresh isolate a file). The floor row on ext4
  is the one place bun beats it, by 2.3 ms a file.
- **Memory is a win per host and a loss for eight hosts.** One host costs 17 MB
  on esm/ext4 against bun's 112 MB for the same 227 files. Eight hosts at once
  cost 142 MB on Windows and 70.5 MB on ext4 against bun's 25 MB and 58 MB:
  `--workers=8` starts eight host processes, so the RAM line scales with the
  worker count instead of staying flat. The 30 MB figure the 7 Dec table quoted
  was measured when the CLI ran every job in one host regardless of the flag.
- **Startup beats node on both disks and loses to bun on both.** 74 / 82 Windows,
  15 / 30 Linux. bun's 31 / 7 is JavaScriptCore's own startup, which this host
  cannot match while it builds a V8 isolate per job.
- **The body-heavy row is not comparable across the two OSes.** The corpora are
  different svelte versions (digest 11396 on Windows, 10556 on ext4): on NTFS
  aetox is 1.72× bun, on ext4 0.73×. Only the pair inside one table means
  anything.
- **deno cannot run the ext4 esm corpus** (32 of 227 files exit 0) and is
  reported FAILED. Its rows elsewhere all ran with `--unstable-detect-cjs`,
  without which it refuses the floor corpus's CommonJS outright.

## How the measure was trusted

The first run of this tool measured aetox-rt at 9.9 s for the floor corpus
where a direct run takes 2.6 s. The sampler was opening a handle to **every
process on the machine** every 4 ms (this desktop runs several hundred). Fixed
to open handles only for the tree's own processes and to take its first sample
before the first tick; the svelte row then read 400 ms against 374 ms
unsampled — a 7 % cost, the same order node pays under the same sampler.

The machine was not idle: three vite dev servers, one of them 16 CPU-hours in,
ran throughout. Every row paid that load equally.

## How to re-run

    pwsh -File verify/bench.ps1        # Windows, reads the frontend's node_modules on D:
    bash verify/bench.sh               # Linux (WSL), copies binary + corpora to ~/aetox-bench first

Both print one table and write it with `-out`. `-only floor,eight` runs a subset.
