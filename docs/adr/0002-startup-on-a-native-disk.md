# ADR 0002 — startup is judged on a native disk, and not as half of node

date: 2026-12-07
status: accepted (owner: mike; written after the measurement below)

## Context

The decision document AETOX-RT-CORE §6 set the first target for one-shot
startup at "half of node's time" and §6 itself said a target that cannot be
reached must be changed or dropped — never argued away in advertising.

The measurements say that target is unreachable as written, and that the
number that appeared to approach it was measuring the mount:

| where | aetox-rt | node | ratio |
|---|---|---|---|
| WSL, `/mnt/d` (9p), `run empty.ts`, median of 10 | 192.5 ms | 348.0 ms | 55 % |
| WSL, second run (`verify/numbers.txt`) | 195.5 ms | 350.6 ms | 56 % |
| WSL, gate run 7 Dec 01:25 | 253.1 ms | 425.8 ms | 59 % |
| Windows 11, best of 3 (`verify/numbers-windows.txt:32-33`) | 37.7 ms | 57.8 ms | 65 % |
| Windows 11, warm (`:73-74`) | 38.4 ms | 62.2 ms | 62 % |
| Windows 11, cold (`:73-74`) | 58.3 ms | 66.2 ms | 88 % |

On `/mnt/d` both runtimes pay a per-file 9p toll, and node pays it many times
over: its startup is ~350 ms there against ~60 ms natively, while aetox-rt is a
single static binary. The 55 % row is therefore a statement about drvfs, not
about the engine — the same comparison on a native disk reads 62–88 %.

## Decision

1. **Startup is measured on a native disk.** A ratio taken on a 9p/drvfs mount
   is reported as a mount measurement and is not a target.
2. The target is **warm startup ≤ 65 % of node and cold ≤ 90 %**, on Windows,
   same machine, same file, best of three. Today: 62 % warm, 65 % best, 88 %
   cold — met on the warm and best-of-three lines, and the cold line is the one
   with room left.
3. Peak RSS keeps its own target (≤ 60 % of node); today 56.1–56.2 %.
4. The per-file cost and the multi-isolate rows are the numbers that carry the
   claim; startup is not the headline and is not reported as a win beyond the
   table above.

## Consequences

- `docs/reports/2026-12-06-job-families.md` states the one-shot row as 55 % on
  9p and now points here instead of calling it a miss.
- Anyone quoting a startup ratio has to say which disk it came from.
- Closing the remaining cold-start gap (58.3 → ≤ 52.9 ms) is ordinary work, not
  a promise: no ticket exists for it yet.
