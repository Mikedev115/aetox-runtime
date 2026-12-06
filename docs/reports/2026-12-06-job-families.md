# Job families — aetox-rt beside node, 6 Dec 2026

The case says "not advertising, measure many jobs, and do not lose on the jobs
an agent runs" (AETOX-RT-CORE §6, as decided). This is that table. Every row
below was produced by `verify/matrix.sh` on this machine on 6 Dec 2026; the raw
output of the run is `.aetox-rt/tmp/matrix/`.

Machine: Linux 6.18.33.2-microsoft-standard-WSL2, x86_64, 16 cores.
node: v22.22.1 (`/mnt/d/Aetox/aetox-runtime/.tools/node/bin/node`).
aetox-rt: 0.1.0, protocol 0.

## Where each side ran

The corpora are copies on ext4 (`$HOME/aetox-bench`), not on `/mnt/d`: on drvfs
every resolve pays the 9p toll and a per-file number there is a number about the
mount, not the runtime (RUN-02 §6). The fixture rows (`empty.ts`,
`compile.mjs`) still read from the repo on `/mnt/d`, and their rows say so.

## The rows

| family | aetox-rt | node | ratio | measured on |
|---|---|---|---|---|
| one-shot cold start, `run empty.ts` ×10, median | 192.5 ms | 348.0 ms | **55 %** | ext4 |
| 227 files (svelte compiler) — aetox one host, node one process a file | 4.0 ms / file | 362.0 ms / file | **1.1 %** | ext4 |
| 154 files (aria-query, no imports) | 2.0 ms / file | 292.0 ms / file | **0.7 %** | ext4 |
| 20 components, 258 modules (`fixtures/svelte/compile.mjs`) | 22.5 s | 34.1 s | **0.66×** (1.5× faster) | drvfs |
| host peak, 227 files in one host | 39 MB | — (one process a file) | — | ext4 |

Both corpora passed every file before the numbers were taken: 227/227 and
154/154 (`grep -c '"ok":true' .aetox-rt/tmp/matrix/many-*.json`). A cost from a
corpus that failed is not a number (RUN-02 C5), and the earlier runs of this
script are why the rule exists: without the `--allow-fs` grant 196 of 227 files
were refused and the per-file cost read *lower*.

What the rows say, with no adjectives:

- The per-file win is the process model, measured again here: one host pays
  192 ms once, node pays 348 ms for every file.
- The compile row is mount-bound on both sides (both read the same 6.5 MB
  package tree over 9p); it shows the direction, not a Linux number.
- The one-shot row is the case's "cold start" and it does **not** meet §6's
  ≤50 % target: 55 %. It is the CLI + host + V8 isolate startup, and no number
  in this repository was taken after an attempt to make it smaller.

## Families with no row, and why

- **build/bundle.** Our bundler is esbuild as a Go library (`internal/bundle`);
  the node-side counterpart would be vite on a *different input* (the harness
  frontend), and two different inputs compared as one row would be a false
  number. The build path has its own gate: F14, 8/8 pages built and booted.
- **dev/watch.** There is no dev server in the runtime yet (ADR 0001 puts it
  after build and test). Nothing to measure.
- **fetch/store.** `aetox-rt fetch` pulls tarballs over the network; a row from
  it changes with the CDN, not with the runtime. F11 proves the store works;
  its speed is not a runtime property.
- **warm node in one process** (no isolation) is the control from RUN-02 §3.5,
  not a family: 2.4 ms a file. It is the one model where this runtime is
  behind, and it buys that by keeping every file's state.

## A finding that is not a row

An `aetox-rtd` process was found alive with `PPID 1`, 48 minutes old, at 99 %
CPU — a host orphaned when the CLI that started it went away (the CLI is what
`timeout` kills in `check.sh`, and `Runner.Close` is not reached then). It was
killed by hand. That is exactly the shape §2.2 forbids ("a job dies, the host
stays healthy"), in the other direction: the host outlived everyone. It is not
fixed here and needs its own ticket.

## How to re-run

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && bash verify/matrix.sh'

First run copies the packages the compiler imports into `$HOME/aetox-bench`
(~30 MB); later runs reuse them. `--allow-fs` is passed to the corpus run
because the corpus imports its siblings under `node_modules`.
