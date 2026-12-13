# Truth: vitest กับ aetox-rt สาม route บน corpus เดียวกัน

2026-12-13 23:26:05–23:51:41 (หน้าต่างเดียว รันต่อกัน 4 ชุด) · `D:\Aetox\aetox-runtime` branch `shim-gaps` ·
corpus `D:\Aetox\Aetox\desktop\frontend` (อ่าน/รันอย่างเดียว ไม่แก้ไฟล์ใด ๆ ในนั้น) ·
`bin\aetox-rt-tools.exe` `--workers=8` · cwd เดียวกันทั้ง 4 ชุด · **ไม่ rebuild** (§1)

## 0. สี่เลขที่ทุก step ถัดไปอ้าง

| อะไร | เลข |
|---|---|
| **vitest** | **591 ไฟล์ · ผ่าน 549 / ล้ม 42** (5,709 เทสต์ผ่าน / 127 ล้ม · pending 37) |
| **differing vs vitest — browser** (`--dom=auto`) | **110** |
| **differing vs vitest — host** (`--dom=host`) | **124** |
| **differing vs vitest — hybrid** (`--dom=hybrid`) | **87** |

จับคู่ได้ครบ 591/591 ทั้งสาม route (missing 0/0, ignored 0) · `vitest-red-we-green = 0` ทุก route ·
`both-red = 42` = ไฟล์ที่ vitest ล้มทั้ง 42 ไฟล์ ⇒ **ไม่มีไฟล์ที่ vitest แดงแล้วเรียวเขียว**
`differing` = ไฟล์ที่ **vitest เขียว แต่ route นั้นแดง** (`vitest-green-we-red`)

## 1. binary: ไม่ rebuild — และหลักฐานว่าไม่ต้อง

| ของ | ขนาด | mtime |
|---|--:|---|
| `bin\aetox-rt.exe` | 61,344,256 B | 2026-12-13 19:30:24 |
| `bin\aetox-rt-tools.exe` | 19,170,816 B | 2026-12-13 19:30:29 |

`git log` หลัง build มี 5 คอมมิต: `c0beb1e` `219496c` (docs/bench) `26ec663` (docs) และ
`a7eae53` `d268ad2` (แตะ `rust/`, `internal/`, `cmd/` 12 ไฟล์) — commit date 20:10 คือ 40 นาทีหลัง build
แต่ **mtime ของไฟล์ทั้ง 12 อยู่ที่ 17:46–17:52** (`rust/src/js/vitest.js` 17:52:37, `internal/tests/tests.go` 17:47:03,
`cmd/aetox-rt/main.go` 17:49:16; `rust/build.rs` ที่ agent อีกตัวค้างไว้ 18:52) ⇒ โค้ดชุดนั้นอยู่บนดิสก์ก่อน build
คอมมิตทีหลังจึงไม่ใช่โค้ดใหม่

ยืนยันจากสตริงที่ฝังอยู่ในไบนารี: `aetox-rt.exe` มี `formatTitle` (collector ใหม่จาก `d268ad2`),
`aetox-rt-tools.exe` มี `withFileTypes` (fs bridge จาก `a7eae53`) ⇒ **ไม่มีอะไรใหม่ให้ build** จึงไม่รัน
`verify/build-windows.ps1` และตัวเลขทั้งหมดข้างล่างมาจากไบนารี 19:30 ตัวเดิม

งาน icon ของ agent อีกตัว (13 ไฟล์: `README.md`, png 8, `.icns`, `.ico`, `rust/build.rs`, `scripts/make-icons.ps1`)
ยังค้างใน worktree — ไม่ถูกแตะ ไม่ถูกคอมมิต

## 2. vitest — 591 ไฟล์ และวิธีนับ skipped

```
cd D:\Aetox\Aetox\desktop\frontend
node node_modules\vitest\vitest.mjs run --reporter=json --outputFile=D:\Aetox\aetox-runtime\.aetox-rt\tmp\parity-vitest.json
```

`npx vitest run --reporter=json` ตัวเดียวกัน เรียกผ่าน `node` เพื่อจับ stopwatch ได้ตรง · exit 1 ·
stopwatch **254.8 s** · json 2,884,246 B · stderr 31,597 B (`Not implemented: HTMLCanvasElement's getContext()` ซ้ำ ๆ จาก jsdom)

| | |
|---|---|
| `testResults[]` | **591** = จำนวนไฟล์ที่ vitest ค้นพบ (default include ของ vitest 4) |
| status `passed` / `failed` | 549 / 42 |
| เทสต์ | 5,709 ผ่าน / 127 ล้ม / **37 pending** / 0 todo |

591 ไม่ใช่เลขเดา: `*.test.ts` ใต้ `src\test` มี 591 ไฟล์ (นับเองด้วย glob เดียวกับ default include, ไม่มีไฟล์เทสต์นอก `src\test`)
และ `Discover` ของ aetox-rt ก็คืน 591 ⇒ สองฝั่งเห็น corpus เดียวกัน

**ไฟล์ที่ `status: skipped` ทั้งไฟล์: ไม่มี.** status ที่ปรากฏมีแค่ `passed` (549) กับ `failed` (42) และ 549+42=591
pending 37 ตัวเป็นเทสต์เดี่ยวในไฟล์ที่ยังมี verdict ของตัวเอง จึงถูกนับตามไฟล์นั้น
ถ้ารอบหน้าพบไฟล์ที่ status เป็น `skipped`/`pending` ทั้งไฟล์: `bench/parity.mjs` **ไม่นับเป็นเขียวหรือแดง**
แต่จัดเข้า `ignored-in-vitest` และตัดออกจาก differing (หัวไฟล์ `bench/parity.mjs` บรรทัด 109–127) — รอบนี้ `ignored=0`

## 3. สาม route — ตัวเลขในหน้าต่างเดียว

```
cd D:\Aetox\Aetox\desktop\frontend
D:\Aetox\aetox-runtime\bin\aetox-rt-tools.exe test --workers=8 --dom=<auto|host|hybrid> --include=*.test.ts src\test
```

| route | `--dom` | verdict บรรทัด | ผ่าน / ล้ม | differing vs vitest | wall_ms (tool) | stopwatch (Measure นอก) | peak / runner RSS | timeouts (report) |
|---|--|--:|--:|--:|--:|--:|--:|--:|
| **browser** | `auto` | 591 | 439 / 152 | **110** | 525,401 | 554.6 s | 101 / 781 MB | 0 |
| **host** | `host` | 591 | 425 / 166 | **124** | 349,963 | 350.8 s | 482 / 734 MB | 0 |
| **hybrid** | `hybrid` | 591 | 462 / 129 | **87** | 358,913 | 360.2 s | 507 / 823 MB | 0 |

- ทุก ndjson: **591 บรรทัด `ev:"test"` = 591 ไฟล์ไม่ซ้ำ** (ตรวจ unique แล้ว) + 1 บรรทัด `ev:"report"` — 1 verdict ต่อไฟล์จริง
- `killed=0` ใน report ทุกฉบับ แต่ระดับไฟล์ host มี 12 `killed (timeout)` + 6 `killed (heap)` — §7
- browser ใช้ `C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe` · host ใช้ `happy-dom@21.0.4` · hybrid ใช้ทั้งสอง
- stopwatch − wall_ms: browser +29.2 s · host +0.9 s · hybrid +1.3 s (ส่วนที่อยู่นอกนาฬิกาของ tool)
- `.err`: browser **0 B** · host 5,084 B · hybrid 91 B

## 4. differing แยกหมวด (bench/parity.mjs)

```
node bench\parity.mjs --ours=.aetox-rt/tmp/parity-<route>.ndjson --vitest=.aetox-rt/tmp/parity-vitest.json --verbose
```

| route | same | **vitest-green-we-red** | vitest-red-we-green | both-red | missing in vitest / ours | ignored | differing= |
|---|--:|--:|--:|--:|--:|--:|--:|
| browser | 439 | **110** | 0 | 42 | 0 / 0 | 0 | **110** |
| host | 425 | **124** | 0 | 42 | 0 / 0 | 0 | **124** |
| hybrid | 462 | **87** | 0 | 42 | 0 / 0 | 0 | **87** |

ผลเต็ม (มีข้อความของทั้งสองฝั่งต่อไฟล์): `.aetox-rt/tmp/parity-browser.txt`, `parity-host.txt`, `parity-hybrid.txt`

## 5. ไฟล์ที่ `vitest-green-we-red` — 20 ไฟล์แรกต่อ route

รายการเต็ม: `.aetox-rt/tmp/parity-<route>-weread.txt`

**browser — 110 ไฟล์** (แสดง 20 · เหลือ 90)
```
archiveSweep  artifacts  askCard  audioDevices  avatarSettings  awake  bootSplash  brainPanel
brainSources  browsedFileTree  browserFavicon  browserOpenOrder  browserPaneVisibility  browserReglue
browserSessionRestore  browserViewport  capabilityLoad  capabilityProgress  channelSettingsHub  chatBottom
```

**host — 124 ไฟล์** (แสดง 20 · เหลือ 104; `[killed …]` = infrastructural ไม่ใช่ verdict ของ shim)
```
agentBase [killed (timeout)]   agentLookSettings [killed (heap)]   agentMemorySettings [killed (heap)]
agentThinkLevel [killed (heap)]   archiveSweep   artifacts   askCard   audioDevices   avatarSettings
awake   backgroundPreset   bootSplash   brainPanel   brainSources   browsedFileTree   browserFavicon
browserHistory   browserOpenOrder   browserPaneVisibility   browserReglue
```

**hybrid — 87 ไฟล์** (แสดง 20 · เหลือ 67)
```
archiveSweep  artifacts  askCard  audioDevices  avatarSettings  awake  bootSplash  brainPanel  brainSources
browsedFileTree  browserFavicon  browserOpenOrder  browserPaneVisibility  browserReglue  browserViewport
capabilityLoad  channelSettingsHub  chatScrollPin  ChatStats  clipboardPaste
```

## 6. ไฟล์ไหนเป็นของ route ไหน (จากชุด we-red)

| กลุ่ม | จำนวน |
|---|--:|
| แดงทั้ง 3 route | **85** |
| แดงเฉพาะ browser | 24 |
| แดงเฉพาะ host | 38 |
| แดงเฉพาะ hybrid | 2 (`clipboardPaste`, `regenerate` — ทั้งคู่ `the test file printed no result`) |
| browser+host (hybrid เขียว) | 1 (`inspTabs` — browser `expected 0 to be 60`, host `printed no result`) |
| union ทั้งสาม route | **150** (จาก 549 ไฟล์ที่ vitest เขียว = 27.3 %) |

อ่านได้ว่า: **85 ไฟล์คือแกนที่ไม่มี route ไหนรอด** · hybrid ไม่เพิ่มไฟล์เชิง semantic เลย (85 + 2 ตัวที่ล้มเพราะ infra)
· browser เพิ่ม 25 · host เพิ่ม 39

## 7. ที่ล้มเพราะ infra ไม่ใช่เพราะ shim

`host` report บอก `timeouts=0 killed=0` แต่สตรีมระดับไฟล์มี 18 ตัวที่ถูก kill (timeout 12 / heap 6) และอีก 5 ที่ load
ไม่ขึ้นด้วยเหตุอื่น — **ตัวนับใน report ไม่นับทั้ง 23** (นับจาก `code:"load"` + ข้อความ):

| route | load failures | ในนั้น `killed (timeout)` | `killed (heap)` | `printed no result` | อื่น ๆ |
|---|--:|--:|--:|--:|--:|
| browser | 1 | 0 | 0 | 0 | 1 (`starters`: fs bridge ปฏิเสธ path นอก project) |
| host | 23 | **12** | **6** | 1 | 4 (`starters` ENOENT, `node:inspector/promises` ไม่มี, `dom: installer.install is not a function`, `null`) |
| hybrid | 3 | 0 | 0 | 2 | 1 (`starters` เหมือน browser) |

host stderr มี `job 1 passed its wall guard (35s), sent job.cancel` 8 ครั้ง + `job stopped here` 4 บล็อก
(happy-dom `connectedToNode`) — หลักฐานว่ามีการตัด job ที่ค้างด้วย wall guard 35 s ไม่ใช่ verdict ของ shim
(8 ครั้ง ≠ 12 ไฟล์: บางไฟล์ timeout โดยไม่มีบรรทัด wall guard ของตัวเอง)
`starters.test.ts` ล้มเหมือนกัน 2 route ด้วย `D:/Aetox/Aetox/internal/command/presets is outside the project`
— ช่องเดิมของ §5 ใน note รอบก่อน (สิทธิ์อ่านนอก project) ไม่ใช่ของใหม่

## 8. เหตุผลที่ล้ม (bucket ของข้อความแรก, we-red เท่านั้น)

| อันดับ | browser (110) | host (124) | hybrid (87) |
|--:|---|---|---|
| 1 | `expected {} to be null` 12 | `expected {} to be null` 15 | `expected {} to be null` 12 |
| 2 | `Illegal invocation` 11 | `vi.resetModules: this runtime evaluates a file's module graph once…` 9 | `vi.resetModules…` 9 |
| 3 | `vi.resetModules…` 9 | `killed (timeout)` 7 | `Cannot set property clipboard of #<Navigator>…` 4 |
| 4 | `Cannot set property clipboard…` 4 | `killed (heap)` 5 | `vi3.mocked(...).getMockImplementation is not a function` 3 |
| 5 | `vi3.mocked(...).getMockImplementation is not a function` 3 | `expected null to be truthy` 4 | `Illegal invocation` 3 |

`ChatStats` ยังเป็น flake เดิม: browser/hybrid `expected " 0 tok" to match /[1-9]\d* tok/`, host ตายด้วย `killed (timeout)`

## 9. wall: รอบนี้ใช้เทียบ **ระหว่าง route ในหน้าต่างนี้** เท่านั้น

browser วันนี้ 525.4 s แต่รอบ 19:46 (§4.1 ของ `2026-12-13-shim-gaps.md`) ไบนารีเดียวกันวัดได้ 233.2 s บน corpus
590 ไฟล์ — **ช้ากว่า 2.25 เท่าโดยอธิบายจากหลักฐานในหน้านี้ไม่ได้** sampler ไม่เห็นโปรแกรมอื่นแย่งมากกว่ารอบนั้น
(Defender 220–353 % มีทั้งสองรอบ, `busy_est` 74–97 % รอบนี้ vs 76–94 % รอบนั้น) · corpus ต่างกัน +1 ไฟล์
(`liverebuild.test.ts` เข้ามา; 590 → 591, ไม่มีไฟล์หาย) · host 350.0 s / hybrid 358.9 s รอบนี้ไม่มีตัวเทียบ (รอบก่อนวัดเฉพาะ auto)
⇒ อย่าใช้ wall รอบนี้เทียบกับ 233.2 s ของรอบก่อน ให้เทียบในตาราง §3 เท่านั้น

## 10. โปรแกรมที่แย่ง CPU (sampler: `.aetox-rt/tmp/sample-procs.ps1`)

ไฟล์ดิบ: `.aetox-rt/tmp/parity-truth.procs.txt` (ก่อน/ระหว่างทุก 90–120 s/หลัง ทุกชุด)

| เวลา | อะไรแย่ง | ตัวเลข |
|---|---|---|
| ก่อนเริ่ม 23:26:13 | Defender, `pwsh` (sampler), Roblox, msedge 6, node 3 | MsMpEng 182 %, Roblox 50 %, `busy_est` 40 % |
| vitest +90 s / +214 s | vitest เอง (node 21→40 โปรเซส) | node 495 %→780 %, ws 4,386→4,107 MB, `busy_est` 61→81 % |
| browser +214 s | งานเราเอง + Defender | aetox-rt-tools 672 %, MsMpEng 353 %, `busy_est` 91 % |
| browser +455 s | Edge 12 ตัวจากงานเรา + Defender | msedge 12 (cpu 0 %, งานรอ I/O), `busy_est` 87 % |
| host +211 s | งานเราเอง + Defender | aetox-rt-tools 4 %, MsMpEng 356 %, `busy_est` 41 % |
| hybrid +333 s | งานเราเอง + Edge 22 ตัว + Defender | msedge 96 %, aetox-rt-tools 340 %, `busy_est` 99 % |
| หลังจบ 23:51:41 | เหลือ Defender + Roblox + go 1 (idle) | MsMpEng 233 %, Roblox 75 %, `busy_est` 36 % |

ไม่มี `cargo/rustc/link` ตลอดหน้าต่าง (agent อีกตัวไม่ได้ build) — `go` ปรากฏ 1 ตัวตอนจบ, cpu 0 %

## 11. คำสั่งจริง + ไฟล์ที่เขียน

```
pwsh -NoProfile -File .aetox-rt\tmp\parity-truth.ps1        → ทั้ง 4 ชุด + sampler ในหน้าต่างเดียว
  node node_modules\vitest\vitest.mjs run --reporter=json --outputFile=…\parity-vitest.json
  bin\aetox-rt-tools.exe test --workers=8 --dom=auto|host|hybrid --include=*.test.ts src\test
node bench\parity.mjs --ours=…\parity-<route>.ndjson --vitest=…\parity-vitest.json --verbose
node .aetox-rt\tmp\parity-detail.mjs                        → we-red list + overlap + buckets
```

เขียนใหม่ทั้งหมดใต้ `.aetox-rt/tmp/` (gitignored): `parity-vitest.json` `parity-vitest.log` `parity-vitest.err`
· `parity-{browser,host,hybrid}.ndjson` + `.err` + `.txt` (parity เต็ม) + `-weread.txt`
· `parity-truth.ps1` `parity-truth.summary.txt` `parity-truth.procs.txt` `parity-detail.mjs`
· scratch ก่อนหน้าต่าง: `smoke-vitest.json` `smoke-host.ndjson` `smoke-host.err`
ไฟล์เดียวที่คอมมิต: note นี้

## 12. ที่ยังเปิด

| ของที่ค้าง | หลักฐานจากรอบนี้ |
|---|---|
| 85 ไฟล์ที่แดงทั้ง 3 route | แกนของงาน — แก้ที่ shim/mock ก่อน route ไม่ช่วย |
| host ตายด้วย wall guard 35 s 12 ไฟล์ + heap 6 ไฟล์ | ไม่ใช่ verdict ของ shim; report `timeouts=0` ทำให้เลขนี้หายจากหัวสรุป |
| browser ช้ากว่ารอบก่อน 2.25 เท่า (525 vs 233 s) | binary เดียวกัน corpus +1 — ยังไม่อธิบาย |
| `starters` นอก project | เหมือนรอบก่อน ไม่เปลี่ยน (สิทธิ์เจ้าของ) |
| `ChatStats` | flake เดิม ยังไม่หาย |
