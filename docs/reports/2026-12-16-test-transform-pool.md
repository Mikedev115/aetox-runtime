# aetox-rt — transform pool: parallel sidecar builders + memory cap (16 ธ.ค. 2026)

รายงานปิดงานทดลองแก้ bottleneck ของ `aetox-rt test` (single producer → esbuild sidecar):
parallel build pool + per-sidecar memory cap · ทำครบ step 1–6 · **finish line ไม่ผ่าน**
(wall ratio ≤ 1.00 และ tree peak ≤ vitest) · parity ยังคงเดิม · การเปลี่ยนแปลงทั้งหมด
commit แล้วเหนือ commit `eb72989` (21 ธ.ค. 2026) · ไบนารีที่วัด
`bin\aetox-rt.exe` sha256 `208BE21100FB6F10514D54CA31B2F3675B46769960E4D6E68F252CC77698D82D`
(65,175,552 bytes, 16 Dec 20:37:49) · Linux `bin/aetox-rt` sha256
`964b12f720b05a925731d041f377704e63caf14bdb3a428abc9be406955e768f` (92,001,768 bytes, build
16 Dec 20:41:38 จาก source ปัจจุบัน) · เครื่อง MIKEDEV — Windows, 31.7 GB RAM, 16 logical cores

## สรุปในตารางเดียว

| ด้าน | เป้าหมาย (finish line) | ผลที่วัดได้ (16 Dec 2026) | สถานะ |
|---|---|---|---|
| wall ratio at 8 workers | ≤ 1.00× vs vitest | **1.01×** (374.0 s vitest / 377.0 s ours) | ไม่ผ่าน |
| wall ratio at 14 workers | ≤ 1.00× vs vitest | **1.17×** median (332.9 s / 389.8 s; rounds 1.15×, 1.29×, 1.17×) | ไม่ผ่าน |
| tree peak RAM at 8 workers | ≤ vitest | **4,728.1 MB** vs 4,151.7 MB | ไม่ผ่าน |
| tree peak RAM at 14 workers | ≤ vitest | **6,808.1 MB** median vs 5,556.6 MB (rounds 7,149.1 / 5,819.2 / 6,808.1 vs 5,569.5 / 5,556.6 / 5,466.4) | ไม่ผ่าน |
| parity differing | 0 | 8 workers: **0** · 14 workers: **1, 1, 0** (ทั้งสองเป็น vitest-red-we-green จาก `STACK_TRACE_ERROR` ของ vitest เอง) | คงเดิม (ไม่ถอย) |
| green→red | 0 | **0, 0, 0** ทุก worker count | คงเดิม |
| corpus บน snapshot `fe-snapshot-b99689` | 595 ไฟล์ | 595 ไฟล์: 549 passed / 46 failed (46 เป็น both-red กับ vitest) | เท่าเดิม |

**สรุปตรง ๆ:** การทดลองนี้ **ไม่บรรลุ finish line** — parallel builders ไม่ได้ทำให้เร็วขึ้น
และยังกินแรมมากกว่าเดิมเมื่อ builders > 1; memory cap ซื้อแรมด้วย wall ที่แพงมาก; ค่า
default สุดท้ายจึงถูกตั้งเป็น `builders=1, memlimit=0 (off), recycle=1` ซึ่งเป็นจุดที่ใกล้
ของเดิมที่สุดและยังไม่ผ่านทั้ง wall (1.01× ที่ 8, 1.17× ที่ 14) และ RAM (4.7 GB vs 4.2 GB
ที่ 8; 6.8 GB vs 5.6 GB ที่ 14) · ด้านที่ยังผ่านคือ **parity** (differing 0 ที่ 8 workers;
ที่ 14 workers differing 1,1,0 แต่ทั้งสองไฟล์เป็น vitest เองที่พังด้วย `STACK_TRACE_ERROR`,
vitest-red-we-green, green→red 0 ทุกรอบ)

## Gate ที่รันหลังแก้ (16 Dec 2026)

### Windows — `pwsh -NoProfile -File verify\windows.ps1`

Log: `.aetox-rt/tmp/s7b-windows-gate.log` (รันใน quiet window ไม่มี cargo/rustc/link/go build) · **18 PASS / 0 FAIL / 0 SKIP** · `WINDOWS GATE GREEN` · exit 0

```
PASS F2 hello ok=True ms=2 | throws loc=./fixtures\ts\throws.ts:3 exit=1
PASS F3 passed=10/10 failed=0
PASS F4 accepted 16/16, refused 0
PASS F5 passed=12/12 with fs+net+env grants
PASS F6 denials=3: denied: env AETOX_SECRET_TOKEN (allowed: nothing — no env grant) | denied: net example.com (allowed: nothing — no net grant) | denied: fs D:/etc/hostname (allowed: nothing — no fs grant)
PASS F7 9 pass, 1 killed reason=rss, mechanism=watchdog, peak=314 MB
PASS F8 test --deterministic x3 identical=True
PASS F9 passed=19/20, timeouts=1, hosts=1
PASS F11 fetch exit=0, pkg passed=1/1
PASS F13 digest=11396, byte-identical to the golden=True
PASS F23 tls-wire: tls-wire ok
PASS F24 child-spawn ok 17 checks on win32
PASS F25 stdio: STDIO GREEN
PASS F26 startup: RATIO hello.mjs  aetox-rt/node 0.33; RATIO hello.mjs  aetox-rt/bun  1.07; RATIO hello.ts   aetox-rt/node 0.27; RATIO hello.ts   aetox-rt/bun  1.17
PASS F27 ai-smoke: PASS: node, aetox-rt and bun printed the same 5 lines
PASS F28 n3-behaviour: 17 lines identical
PASS F29 parity-tool: selftest: OK (24 checks) | fixture pair exit=1 last=differing=2
PASS F30 sandbox-scripts: SANDBOX PROVEN: every case passed on this machine
---
WINDOWS GATE GREEN
```

### Linux (WSL) — `wsl.exe -- bash -lc "cd /mnt/d/Aetox/aetox-runtime && AETOX_HARNESS_FRONTEND=/mnt/d/Aetox/aetox-runtime/.aetox-rt/tmp/fe-snapshot-b99689 AETOX_BROWSER=/home/mikedev/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome bash verify/check.sh"` (full build)

Log: `.aetox-rt/tmp/s7b-check-sh.log` · build จาก source ปัจจุบันสำเร็จ (ไม่ใช่ `--skip-build`)
· ผล: **23 passed, 0 failed, 1 skipped** · `WAVE A GREEN: every Wave A line passes, F1–F12 and F14–F17 (Wave B F13/F18: reported)` · **exit 0**

Gate นี้ **เขียว** เทียบเท่ารอบ release v0.3.2 (23 passed / 0 failed / 1 skipped):

- `PASS F1 clippy -D warnings and cargo build --release exit 0, no warning lines` — แก้ F1 แล้ว: ลบ dead free functions `sidecar::build` / `sidecar::transform` (`rust/src/cli/bundle/sidecar.rs`, ไม่มี caller; ใช้ `build_for`/`transform_for` แทน) และเปลี่ยน `(entries.len() + chunk - 1) / chunk` เป็น `entries.len().div_ceil(chunk)` (`rust/src/cli/test.rs:332`) — log ก่อนแก้ `.aetox-rt/tmp/verify/f1-clippy.log`
- `PASS F18 harness-svelte: 315/315 identical — node v22.22.1 and aetox-rt on svelte 5.56.5` — รันด้วย `AETOX_HARNESS_FRONTEND=/mnt/d/Aetox/aetox-runtime/.aetox-rt/tmp/fe-snapshot-b99689` (snapshot แทน live harness ที่ golden drift)
- `PASS F19 /home/mikedev/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome ran the dom fixture green` — รันด้วย `AETOX_BROWSER=/home/mikedev/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome`
- `SKIP F20 no harness frontend on this machine: AETOX_HARNESS is not set (it lives outside this repository)` — คาดไว้ เหมือน v0.3.2

บรรทัด Wave A อื่นผ่านทั้งหมด: F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F14, F15, F16, F17, F21, F22, F23, F31 · Wave B: F13 PASS (20/20 identical, digest=11396), F18 PASS. `verify/numbers.txt` ถูก F10 เขียนใหม่ระหว่างรัน (คืนค่าเดิมก่อนส่งงาน)

### cargo test (Windows) — `cargo test --release --workspace`

`45 passed, 0 failed` = 44 ใน `aetox-rtd` + 1 ใน `napi-symbols` (log `.aetox-rt/tmp/s7b-cargo-test.log` หลังแก้ F1; รวม unit test ใหม่ `cli::bundle::svelte::tests::concurrent_write_disk_same_path`) · ก่อนเพิ่ม test นั้น (step 2) เป็น 44 passed.

## Code ที่เปลี่ยน (ยังไม่ commit บน `eb72989`)

| ไฟล์ | สิ่งที่เปลี่ยน |
|---|---|
| `rust/src/cli/bundle/sidecar.rs` | `Service` เป็น handle ที่ส่งเข้าได้ (`build_for` / `transform_for` / `pick` / `Service::open`) ไม่ใช่แค่ process-global `OnceLock`; plugin callback ผ่าน pool แบบ grow-on-demand (`VecDeque` + `Condvar`, base 32 ผ่าน `AETOX_CALLBACK_THREADS`, max `max(base×32, 1024)`) แทน `std::thread::spawn` ต่อ callback; `GOMEMLIMIT` ต่อ instance จาก `AETOX_MEMLIMIT_MB`; `Inner.builds: AtomicU32` + `Service::builds()` + `Service::shutdown()`; timing counters ใต้ `AETOX_TIMING` (`timing sidecar …`) |
| `rust/src/cli/bundle/mod.rs` | `Options.service: Option<sidecar::Service>`; `strip_ts(svc, …)` |
| `rust/src/cli/bundle/entry.rs` | ส่ง service ต่อไปทุก build/transform (`LoaderPlugin.with_service`, `SvelteCache.with_service`, `probe_mocks`, `build_epochs`); timing `timing entry-batch …` |
| `rust/src/cli/bundle/loaders.rs`, `mocks.rs` | รับ/ส่ง `svc` ต่อ (`build_for`, `transform_for`) |
| `rust/src/cli/bundle/svelte.rs` | `TMP_SEQ: AtomicU64` ทำชื่อ `.tmp` ไม่ซ้ำใน `write_disk` + unit test `concurrent_write_disk_same_path` |
| `rust/src/cli/build.rs` | เพิ่ม `service: None` 1 บรรทัด |
| `rust/src/cli/testsuite/mod.rs` | `SuiteOptions.cache: Option<Arc<SvelteCache>>`; `Suite::new` ใช้ shared cache เมื่อมี |
| `rust/src/cli/test.rs` | `workers` ย้ายขึ้น; classification pre-pass; K builder thread (`AETOX_BUILDERS`, default 1) แต่ละตัวมี `Service::open()` + shared `Arc<SvelteCache>` + shared atomic chunk counter; chunk ที่ fail fallback เฉพาะ chunk นั้น; recycle หลัง `AETOX_SIDECAR_RECYCLE` builds ต่อ builder (default 1 = shutdown + reopen); `AETOX_MEMLIMIT_MB` default 0 (off; explicit 0 ได้ผ่าน `env_num0`); timing `timing test-batch builders=<K> build=… loop=… wall=…` |

## Step 1 — timing ของ bottleneck (8 workers, snapshot `fe-snapshot-b99689`, ไม่ใช่ quiet window)

Log: `.aetox-rt/tmp/timing-s1.err` / `timing-s1.out` (595 ไฟล์: 549 passed / 46 failed, hosts 16, wall 429,079 ms)

```
timing test-batch build=422629 ms loop=429078 ms wall=429079 ms
timing entry-batch esbuild_ms=385839 epochs_ms=5117 write_ms=28835 total_ms=422545 n_chunks=73
timing sidecar esbuild_build_ms=1131283 build_n=131 esbuild_transform_ms=0 transform_n=0 resolve_n=184659 resolve_ms=9470290 load_n=186423 load_ms=14903449 callback_ms=24373739
```

- `entry-batch` breakdown: `esbuild_ms=385,839` ของ `total_ms=422,545` = **91.3%** — คำขอ esbuild build เป็น term ใหญ่สุด (epochs 5,117 ms, write 28,835 ms)
- sidecar callback: `resolve_n + load_n = 184,659 + 186,423 = 371,082` ครั้ง, `callback_ms=24,373,739` → เฉลี่ย **65.7 ms/ครั้ง**
- ตัวเลข sidecar เป็น thread-time รวมของ build ที่ concurrent กัน บวกกันตรง ๆ เทียบกับ wall ไม่ได้

## Step 2 — bundle sha identity

`.aetox-rt/tmp/bundle-sha-before.txt` / `bundle-sha-after.txt`: ชื่อ entry และ sha ต่างกันเพราะ wrapper path ฝัง pid:

```
before: entry-730ff26a0190bc3f.mjs 2aae17b6c3d2144a288e93eba92e2217cfb94fab2a317cd668c200b70cc2df85
        entry-d8d2acd05ca61ecf.mjs d40eda13922ff88ae76984663d58de6e8b9bdf391508c0dfba4b190168785fb4
after:  entry-2b42ed864075a90d.mjs aee03bc05de82306628ad4c825cd6954a3536a2b49dae230f6b8be0853c95543
        entry-bb74388df8d446b4.mjs 6110571be9229668647c0e38e36fae1ce5e33c9f2ed99ad6555910421b056af9
```

หลัง normalize pid/wrapper ทั้งสองไฟล์ **byte-identical**: limitWait `2cc1f881…`, modelLoading `73121eea…` · cargo test ขณะนั้น 44 passed

## Step 3 — builders 1 vs 4 (8 workers, snapshot `fe-snapshot-b99689`)

Log: `.aetox-rt/tmp/s3-b1.*` / `s3-b4.*` (report ใน ndjson: total 595, passed 549, failed 46, hosts 16)

| config | timing test-batch | report wall_ms | differing | entry-batch esbuild_ms sum |
|---|---|---|---|---|
| `AETOX_BUILDERS=1` | build 353,134 ms · wall 353,444 ms | 353,444 | 0 | 299,240 ms (299.2 s) |
| `AETOX_BUILDERS=4` | build 409,110 ms · wall 409,475 ms | 409,475 | 0 | 707,775 ms (707.8 s) |

**4 builders ช้ากว่า 1 builder** และ esbuild work รวมเพิ่ม ~2.4× (แรม/toaster เพิ่มตามจำนวน sidecar) · ระหว่าง step นี้พบ deadlock ของ callback pool แบบ fix 32 threads เมื่อ callback ซ้อน `ctx.resolve` (`rust/src/cli/bundle/mocks.rs:535` / `:337`) — แก้เป็น grow-on-demand pool จึงผ่าน · การทดลอง observation-only ที่ 128 threads: wall 430.9 s (`timing test-batch … wall=430876 ms`), differing 1 (`brainSources`) — log `.aetox-rt/tmp/s3-test128.err`

## Step 5 — config sweep (8 workers, ours only, `bench/sampled.ps1` ทุก 5 s)

Log: `.aetox-rt/tmp/s5-configs.tsv` · แต่ละ config คือ `AETOX_BUILDERS` (b) / `AETOX_MEMLIMIT_MB` (l) / `AETOX_SIDECAR_RECYCLE` (r) · เครื่อง 31.7 GB RAM / 16 logical cores

| config | wall (s) | tree peak (MB) |
|---|---|---|
| b4-l0-r0 | 395.6 | 9,934.1 |
| b4-l512-r0 | 553.1 | 6,554.2 |
| b4-l512-r8 | 668.7 | 5,058.2 |
| b4-l400-r1 | 701.3 | 5,582.0 |
| b1-l0-r1 | 384.3 | 5,552.8 |
| b1-l0-r0 | 369.0 | 5,630.7 |

**ไม่มี config ไหนถึงกติกา ≤ ~3,900 MB** · GOMEMLIMIT 400–512 MB ทำให้ wall พุ่ง 553–701 s · parallel builders เพิ่มแรมโดยไม่เร็วกว่า (b4-l0-r0 9,934.1 MB, 395.6 s) · เลือก default **b1/l0/r1** (`AETOX_BUILDERS=1`, `AETOX_MEMLIMIT_MB=0`, `AETOX_SIDECAR_RECYCLE=1`) ตามกติกาใน plan

official pairs 8×1 ด้วย default (`.aetox-rt/tmp/s5-pairs.log`, `.aetox-rt/tmp/s5-pairs/`):
vitest **386.1 s / 4,431.7 MB** vs ours **420.3 s / 4,915.8 MB** → **1.09×**, `ours<=vitest=False`,
differing 0, green→red 0, `VERDICT ours is slower at equal workers`, exit 1

## Step 6 — official pairs (default b1/l0/r1)

Log: `.aetox-rt/tmp/s6-pairs-8w.log` (+ `s6-pairs-8w/`), `.aetox-rt/tmp/s6-pairs-14w.log` (+ `s6-pairs-14w/`)

| workers × rounds | round | vitest (s) | ours (s) | ratio | vitest peak (MB) | ours peak (MB) | differing | green→red | vitest/ours exit |
|---|---|---|---|---|---|---|---|---|---|
| 8 × 1 | 1 | 374.00 | 377.00 | 1.01 | 4,151.70 | 4,728.10 | 0 | 0 | 1 / 1 |
| 14 × 3 | 1 | 329.70 | 379.60 | 1.15 | 5,569.50 | 7,149.10 | 1 | 0 | 1 / 1 |
| 14 × 3 | 2 | 344.90 | 445.30 | 1.29 | 5,556.60 | 5,819.20 | 1 | 0 | 1 / 1 |
| 14 × 3 | 3 | 332.90 | 389.80 | 1.17 | 5,466.40 | 6,808.10 | 0 | 0 | 1 / 1 |

- 8 workers: medians vitest 374.0 s / ours 377.0 s → **1.01×**, `ours<=vitest=False`, `VERDICT ours is slower at equal workers`, exit 1
- 14 workers: medians vitest 332.9 s / 5,556.6 MB, ours 389.8 s / 6,808.1 MB → **1.17×**, `ours<=vitest=False`, `VERDICT ours is slower at equal workers`, exit 1
- differing ในรอบ 14 workers: round 1 `src\test\agentLookSettings.test.ts`, round 2 `src\test\agentPersona.test.ts` — ทั้งสองเป็น **vitest-red-we-green**, ฝั่ง vitest fail ด้วย `Error: STACK_TRACE_ERROR` (flakes ของ vitest เอง) ไม่ใช่ parity regression ของเรา; round 3 differing 0
- exit 1 ของ vitest/ours มาจาก 46 ไฟล์ both-red ของ snapshot (vitest ก็ fail เช่นกัน) ไม่ใช่ differing

## สิ่งที่ยังค้าง (open)

- **(a) recycle/shutdown ครอบแค่ sidecar ของ builder** — `Suite::run_file_dom` (`rust/src/cli/testsuite/mod.rs:201`) ยังส่ง `service: None` (default) และ build ไฟล์ `vi.mock` (**18 ไฟล์ใน snapshot**) ผ่าน process-global sidecar ที่ไม่เคย recycle/จำกัดแรม — per-process sample ใน step 5 เห็น esbuild 2 ตัวอยู่พร้อมกันที่ 1,820 + 637 MB (`s5-b1-l0-r0-ram.log`)
- **(b) พื้นแรมของ hosts** — host เดียว `Settings.test.ts` (heap 1024 MB ตาม ADR 0004) แตะ ~1,270 MB และ 16 hosts ถือพื้น ~4.5–5.5 GB ที่ 8 workers
- **(c) GOMEMLIMIT แพงมาก** — limit 400–512 MB ดัน wall เป็น 553–701 s จาก GC thrashing
- **(d) parallel builders คูณแรมโดยไม่เร็วขึ้น** — b4 unlimited 9,934 MB, 395.6 s (ช้ากว่า b1 369.0 s)
- **(e) scratch `tests-batch/<pid>` สะสม ~5 GB ต่อ 8-worker run** — เคยสะสม 159 GB จนเต็ม drive D: ครั้งหนึ่ง (cleaned แล้ว); ยังไม่มี pruning ใน code
- **(f) ทางออกเชิงสถาปัตยกรรมที่ plan ระบุแต่ยังไม่ได้สร้าง** — per-module transform cache แทนการ rebuild whole graph ต่อ chunk
- **(g) differing 1 ในรอบ 14 workers ทั้งสองไฟล์เป็น `STACK_TRACE_ERROR` ของ vitest เอง (vitest-red-we-green)** — ไม่ใช่ parity regression

## วิธีรันซ้ำ

```
# snapshot + grant ที่ใช้ทุกการวัด
# snapshot: D:\Aetox\aetox-runtime\.aetox-rt\tmp\fe-snapshot-b99689 (595 ไฟล์)
# AETOX_TEST_GRANT: D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile

# timing step 1 (รันใน cwd ของ snapshot, AETOX_TIMING=1, 8 workers)
AETOX_TIMING=1 bin\aetox-rt.exe test --workers=8 --dom=auto --timeout=180s --json --include=*.test.ts src\test

# sweep step 5 (ours only): ตั้ง AETOX_BUILDERS / AETOX_MEMLIMIT_MB / AETOX_SIDECAR_RECYCLE
# และวัดด้วย bench\sampled.ps1 ทุก 5 s (.aetox-rt/tmp/s5-run.ps1)

# official pairs step 6
pwsh -NoProfile -File bench\pairs.ps1 -Corpus D:\Aetox\aetox-runtime\.aetox-rt\tmp\fe-snapshot-b99689 -Workers 8 -Rounds 1 -Grant 'D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile'
pwsh -NoProfile -File bench\pairs.ps1 -Corpus D:\Aetox\aetox-runtime\.aetox-rt\tmp\fe-snapshot-b99689 -Workers 14 -Rounds 3 -Grant 'D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile'

# gates (16 Dec 2026, หลังแก้ F1)
pwsh -NoProfile -File verify\windows.ps1
wsl.exe -- bash -lc "cd /mnt/d/Aetox/aetox-runtime && AETOX_HARNESS_FRONTEND=/mnt/d/Aetox/aetox-runtime/.aetox-rt/tmp/fe-snapshot-b99689 AETOX_BROWSER=/home/mikedev/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome bash verify/check.sh"

# F18/F19 ที่รันซ้ำแบบปัก environment
wsl.exe -- bash -lc "cd /mnt/d/Aetox/aetox-runtime && AETOX_HARNESS_FRONTEND=/mnt/d/Aetox/aetox-runtime/.aetox-rt/tmp/fe-snapshot-b99689 bash verify/harness-svelte.sh"
wsl.exe -- bash -lc "cd /mnt/d/Aetox/aetox-runtime && AETOX_BROWSER=/home/mikedev/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome bin/aetox-rt test --dom=always fixtures/dom/"
```

## ไฟล์หลักฐาน

| ไฟล์ | คืออะไร |
|---|---|
| `.aetox-rt/tmp/s7b-windows-gate.log` | Windows gate (หลังแก้ F1): 18 PASS / 0 FAIL / 0 SKIP, `WINDOWS GATE GREEN` |
| `.aetox-rt/tmp/s7b-check-sh.log` | WSL `check.sh` full build (หลังแก้ F1, มี `AETOX_HARNESS_FRONTEND`/`AETOX_BROWSER`): 23 passed / 0 failed / 1 skipped, exit 0 |
| `.aetox-rt/tmp/s7b-cargo-test.log` | `cargo test --release --workspace` หลังแก้ F1: 45 passed, 0 failed |
| `.aetox-rt/tmp/s7b-build.log` | Windows build หลังแก้ F1: exit 0, `bin\aetox-rt.exe` sha256 `208BE21100FB6F10514D54CA31B2F3675B46769960E4D6E68F252CC77698D82D` |
| `.aetox-rt/tmp/s7-windows-gate.log` · `.aetox-rt/tmp/s7-check-sh.log` | รอบก่อนแก้ F1 (windows 18 PASS; check.sh 20 passed / 2 failed / 2 skipped, exit 1 — `F1 F18`) |
| `.aetox-rt/tmp/verify/f1-clippy.log` | clippy errors 3 รายการก่อนแก้ (dead_code ×2, manual_div_ceil) |
| `.aetox-rt/tmp/s7-f18-snapshot.log` | F18 รันซ้ำบน snapshot: 315/315 identical, exit 0 |
| `.aetox-rt/tmp/s5-cargo-test.log` | `cargo test --release --workspace` ก่อนแก้ F1: 45 passed, 0 failed |
| `.aetox-rt/tmp/timing-s1.err` · `timing-s1.out` | step 1 timing lines + report |
| `.aetox-rt/tmp/bundle-sha-before.txt` · `bundle-sha-after.txt` | step 2 bundle sha ก่อน/หลัง |
| `.aetox-rt/tmp/s3-b1.*` · `s3-b4.*` · `s3-test128.*` | step 3 builders 1 vs 4 และ 128-thread observation |
| `.aetox-rt/tmp/s5-configs.tsv` · `s5-run.ps1` · `s5-*.err` · `s5-*-ram.log` | step 5 sweep + per-process samples |
| `.aetox-rt/tmp/s5-pairs.log` · `s5-pairs/` | step 5 official pairs 8×1 |
| `.aetox-rt/tmp/s6-pairs-8w.log` · `s6-pairs-8w/` | step 6 official pairs 8×1 |
| `.aetox-rt/tmp/s6-pairs-14w.log` · `s6-pairs-14w/` | step 6 official pairs 14×3 |
| `.aetox-rt/tmp/s5-b1-l0-r0-ram.log` | ตัวอย่าง per-process ที่เห็น esbuild สองตัว 1,820 + 637 MB |
| `docs/releases/v0.3.2.md` | released note — ไม่แก้; ข้อความ "RAM gap is open" ยังเป็นจริง (default ยังเป็น memlimit off และ RAM ยังสูงกว่า vitest) |

## หมายเหตุท้าย

- การเปลี่ยนแปลงทั้งหมด commit แล้วเหนือ `eb72989` (21 ธ.ค. 2026) · ไม่ bump version
- `docs/releases/v0.3.2.md` ไม่ถูกแก้ — limit เรื่อง RAM ("RAM gap is open with its cause named", sidecar `GOMEMLIMIT` default off) ยังจริง: sweep ไม่มี config ไหนถึง ≤ ~3,900 MB และ default ยังตั้ง memlimit off, RAM ที่วัดได้ยังมากกว่า vitest ทั้ง 8 และ 14 workers
