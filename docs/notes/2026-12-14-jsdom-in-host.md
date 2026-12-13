# jsdom ใน host — `--dom=auto` ใช้ environment ที่ project ประกาศ

2026-12-14 · branch `shim-gaps` · corpus `D:\Aetox\Aetox\desktop\frontend` (อ่าน/รันอย่างเดียว) ·
`bin\aetox-rt-tools.exe` rebuild จาก `verify/build-windows.ps1` แล้ว · `--workers=8`

## 0. ผลที่ได้

| route | `--dom` | ผ่าน / ล้ม | differing vs vitest | wall_ms (tool) | browser process |
|---|--|--:|--:|--:|--:|
| **jsdom in host (รอบนี้)** | `auto` | **490 / 101** | **59** | **248,775** | **0** |
| browser | `auto` (เดิม) | 439 / 152 | 110 | 525,401 | 1 Edge, 8 pages |
| host (happy-dom) | `host` | 425 / 166 | 124 | 349,963 | 0 |
| hybrid | `hybrid` | 462 / 129 | 87 | 358,913 | 1 Edge |

- `differing` = `vitest-green-we-red` 59 + `vitest-red-we-green` 0 · matched 591/591 · both-red 42 ·
  missing 0/0 · ignored 0 (`node bench/parity.mjs --ours=.aetox-rt/tmp/jsdom-auto.ndjson
  --vitest=.aetox-rt/tmp/parity-vitest.json`)
- ทุกไฟล์ที่ต้อง DOM รันใน host: ndjson 591 บรรทัด = `via:"host"` **453**, ไม่มี via **138**
  (ไฟล์ `@vitest-environment node` หรือไฟล์ที่ไม่ import vitest), `via:"browser"` **0**
- report: `dom:"jsdom@29.1.1"`, `hosts:16`, `peak_rss_mb:471`, `runner_peak_rss_mb:701`,
  `wall_ms:248775` · stopwatch นอกเครื่อง 249,159 ms (4 m 10 s) — ต่างจาก wall 384 ms
- jsdom 29.1.1 คือตัวที่ project มีเองใน `node_modules` (ไม่ใช่ store ของ runtime)

## 1. สิ่งที่เปลี่ยน

| ไฟล์ | อะไร |
|---|---|
| `internal/tests/tests.go` | `DOMLibrary(root, env)`: `env` คือ environment ที่ project ประกาศ (หรือ docblock ของไฟล์) — `AETOX_DOM_MODULE` ยังชนะทุกอย่าง, `jsdom`/`happy-dom` หา **ชื่อนั้น** ใน `node_modules` ของ project → `.aetox-rt/store` → store ของ runtime, ไม่พบ jsdom → fallback happy-dom พร้อมธง `Fallback`/`Wanted`, `node`/`""` → ไม่ต้องมี library, ชื่ออื่น → error ที่แปลว่า "in-host ไม่ได้" ให้ caller ใช้ browser · เพิ่ม `DOMEnvironment`, `InHostDOM`, `DOMRoute` |
| `internal/tests/jsdom-window.mjs` (ใหม่, embed) | wrapper ที่ `dom.mjs` เรียกอยู่แล้วในคอมเมนต์: jsdom export `JSDOM` ไม่ใช่ `Window` — โมดูลนี้เขียน beside driver ทุก run โดย import entry ของ jsdom ตัวที่หาเจอ แล้วคืน object ที่มี own property เท่าที่ installer ควรเห็น (เหตุผลใน §2) |
| `cmd/aetox-rt/main.go` | ย้าย `ProjectEnvironment` ขึ้นมาก่อนการหา library (`:527`), `domLibs` แคชต่อ environment, `hostLib` ต่อไฟล์, suite หนึ่งตัวต่อ (worker, library), `--dom=auto` ตัดสินด้วย `DOMRoute(mode, env)`, `via` ของทุกไฟลล์ที่ต้อง DOM เป็น `"host"`/`"browser"`, report `dom` เป็นชื่อ library ที่ใช้จริง |
| `internal/tests/tests_test.go` | `TestDOMLibrary` (project มี jsdom / มีแต่ happy-dom / ไม่มีทั้งคู่ / `AETOX_DOM_MODULE` / ไม่ต้องมี page / env ที่ host ให้ไม่ได้), `TestDOMRoute` 9 เคส (4 เคสที่ brief ขอ + docblock node, edge-runtime, hybrid, always), `TestDOMEnvironment` |

`--dom=host` ยังใช้ happy-dom ตัวเดิม (`dom:"happy-dom@21.0.4"`, วัดซ้ำ: mascot 1/1 wall 1,399 ms) ·
`--dom=browser` ยังบังคับ page (mascot: `via:"browser"`, Edge 6 process ตอนรัน, report มี `browser`) ·
`--dom=always`/`never`/`hybrid` ไม่เปลี่ยนเส้นทาง · โครงที่ประกาศ `environment` ไม่มี → auto ยังไป browser
(ทดสอบจริงใน `.aetox-rt/tmp/noproj`: `via:"browser"`, Edge เปิด)

## 2. สามจุดที่ jsdom ต่างจาก happy-dom และต้องแก้ฝั่ง driver

ทั้งหมดอยู่ที่ wrapper ไม่ใช่ `dom.mjs` — สัญญาของ installer (`install(spec)` รับ library ที่ export
`Window`) ไม่ถูกแก้

1. **intrinsics ของ realm** — window ของ jsdom คือ global object ของ vm realm ของมันเอง จึงมี
   own property 490 ตัว ในนั้น 61 ตัวเป็นภาษาของ ECMAScript (`Object`, `Array`, `Promise`, `Error`,
   `Reflect`, `Intl`, `WebAssembly`, …) และ `undefined` เป็น non-configurable ⇒ installer ที่วน
   `Object.getOwnPropertyNames(win)` แล้ว `defineProperty` บน globalThis ของ host จะพังทันที
   (`TypeError`) หรือแย่กว่า: เอา language ของอีกรอบมาแทนของ host ⇒ เอา `HOST` set กรองออก
2. **`performance`** — `Performance-impl.js:15` (`now()`) อ่าน `performance` ตัว **global** ของ host
   ⇒ ถ้าเอา Performance ของ page ไปทับ จะเรียกตัวเองไม่จบ:
   `RangeError: Maximum call stack size exceeded at PerformanceImpl.now … jsdom-window.mjs:57`
   ⇒ กฎเดียวกับ vitest: ชื่อที่ host มีอยู่แล้ว **ไม่ทับ** เว้นแต่เป็นชื่อของ page (`PAGE`)
3. **`addEventListener` ฯลฯ** — jsdom สืบทอด `addEventListener`/`removeEventListener`/
   `dispatchEvent` จาก `EventTarget.prototype` (ไม่ใช่ own property) ⇒ vitest ใส่ชื่อพวกนี้อยู่แล้ว
   (KEYS ของมัน) แต่ installer ของเราวนเฉพาะ own ⇒ `window.addEventListener is not a function`
   ใน 2 ไฟล์ ⇒ wrapper ผูก (bind) ให้กับ window แล้วเพิ่มเป็น own property

`PAGE` คือ `LIVING_KEYS + OTHER_KEYS` ของ vitest 4.1.12 (`vitest/dist/chunks/index.DC7d2Pf8.js`,
อ้าง jsdom's `lib/jsdom/living/interfaces.js`) — คัดลอกทั้งชุดเพื่อให้การตัดสิน "ของ page vs ของ host"
เป็นตัวเดียวกับ vitest · ข้อต่างเดียวที่ตั้งใจ: typed arrays/`ArrayBuffer` อยู่ใน `HOST` ก่อน
จึงไม่ถูกแทนด้วยของ realm ของ jsdom (vitest ใส่ชื่อพวกนี้ใน KEYS) — ของ host ยังเป็นของ host

## 3. 8 ไฟล์เดิม (`--workers=1`)

| ไฟล์ | ผล | via | เทียบ browser route เดิม |
|---|---|---|---|
| localeGuard | ok | (node env) | ok |
| subagentCard | ok | host | ok |
| websiteSurfaces | fail `tests` — หา text "Website" ไม่เจอ | host | fail เดิม (DOM/text ไม่ใช่ route) |
| sessionRestoreProfile | fail `load` — `aetox-rt does not implement 'node:inspector/promises'` | host | **ok บน browser** (page มี shim ของ node) — แพ้เพราะ runtime ไม่ใช่ jsdom |
| guideCatalog | ok | (node env) | ok |
| guideMap | fail `tests` — `plan.strip` | host | fail เดิม (ข้อมูลใน project) |
| starters | fail `load` — ENOENT `D:\Aetox\Aetox\internal\command\presets` | host | fail เดิม (อ่านนอก project) |
| mascot | ok | host | ok |

`wall_ms=18,530` · `hosts=2` (jsdom + host ที่ไม่มี DOM สำหรับไฟล์ node) · Peak Edge process
ระหว่างรัน (`Get-CimInstance` ทุก 300 ms, CommandLine มี `aetox-rt-browser`): **0**
ผล 4/8 เท่ากับ host(happy-dom) บนไฟล์ชุดนี้เป๊ะ (parity-host.ndjson) — ที่หายไป 1 ไฟล์เทียบ browser
คือ `sessionRestoreProfile` ซึ่งเป็นช่องของ runtime (`node:inspector/promises`) ไม่ใช่ของ DOM

## 4. สิ่งที่ยังเปิดอยู่

- `node:inspector/promises` ไม่มีใน runtime — ไฟล์ที่ import มัน (sessionRestoreProfile) แดงทุก
  route ที่เป็น host; บน browser ผ่านเพราะ page มี shim · ถ้าจะปิด ต้องเพิ่ม module ใน `rust/src/js/node/`
- `hosts:16` = 8 worker × 2 suite (jsdom + no-DOM) เพราะไฟล์ `@vitest-environment node` ทำให้
  worker สร้าง host ที่สอง · ลดได้ถ้าให้ suite ที่มี DOM รับไฟล์ no-DOM ด้วย (job ที่ไม่ส่ง `--dom`
  ไม่ติดตั้ง DOM อยู่แล้ว) — ยังไม่ทำในรอบนี้
- `Settings` ยัง `killed (heap)` และ `sidebarRail` "printed no result" เหมือน route อื่น
- Typed arrays ยังเป็นของ host ไม่ใช่ของ jsdom realm (ตั้งใจ — ดู §2)

## 5. Gate

`pwsh -File verify/windows.ps1` → **WINDOWS GATE GREEN** · PASS F2–F25, F28 (14 บรรทัด) ในรอบเต็ม ·
F26/F27 SKIP ในรอบนั้นเพราะมี `go test` ของ agent อีกตัวใน worktree (`go.exe` PID 15392, 0:27:43) —
gate ปฏิเสธวัดในหน้าต่างที่ไม่เงียบ ไม่ใช่ FAIL · รัน `-Only F26,F27` ซ้ำเมื่อ process นั้นจบ:
**PASS F26** (`aetox-rt/node 0.41 · aetox-rt/bun 1.27 · aetox-rt/node 0.33 · aetox-rt/bun 1.41`)
**PASS F27** (node, aetox-rt และ bun พิมพ์ 5 บรรทัดเดียวกัน) ⇒ ครบ 16/16

`go test ./internal/tests ./cmd/...` ผ่าน (TestDOMLibrary 6 เคส, TestDOMRoute 9 เคส,
TestDOMEnvironment 3 เคส)
