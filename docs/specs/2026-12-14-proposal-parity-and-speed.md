# Proposal: ปิด 7 ไฟล์สุดท้าย และทำให้ wall ไม่แพ้ vitest

2026-12-14 · ต่อจาก `docs/notes/2026-12-14-parity.md` (differing 7, wall 256.0 s vs vitest 197.8 s)
· branch `shim-gaps` · corpus `D:\Aetox\Aetox\desktop\frontend` (อ่าน/รันอย่างเดียว)

> เอกสารนี้เป็น **ข้อเสนอ** ยังไม่มีโค้ดเปลี่ยน ตัวเลขทุกตัวมีที่มา: note เดิม (อ้าง `ไฟล์:บรรทัด`),
> การรันใหม่ที่ทำตอนเขียนเอกสารนี้ (§1), หรือ docs ของ Bun / Node / vitest (Sources ท้ายเอกสาร)

## 0. สรุปหนึ่งหน้า

**เป้า:** `differing = 0` และ `wall ≤ vitest` ใน window เดียวกัน โดย `vitest-green-we-red = 0` ทุก step

**สองอย่างที่เจอตอนเขียน proposal นี้ ซึ่งเปลี่ยนแผน:**

1. **ครึ่งหนึ่งของ wall คือ build ที่วิ่งก่อน test ตัวแรกจะเริ่ม.** `AETOX_TIMING=1` บน corpus เต็ม:
   build **141–163 s** แล้วค่อยเริ่ม loop **153–208 s** (§1) — ต่อกันแบบ serial
   (`cmd/aetox-rt/main.go:739-766`) ส่วน vitest ไม่มีช่วงนี้: มัน transform ตอน import ใน worker
   แค่ทำให้สองช่วงนี้ซ้อนกันก็เป็นทางที่ไปถึง `wall ≤ vitest` ได้ โดยไม่ต้องเปลี่ยน byte ของ bundle เลย
2. **Settings ไม่ได้ leak.** vitest ใช้ **~1.9 GB** กับไฟล์นี้ไฟล์เดียว (103 passed / 24 skipped);
   เราใช้ **1,119 MB** และ **ผ่าน** ที่ heap 1024 MB ใน 26.6 s (vitest 38.9 s) (§5)
   เพดาน 512 MB ของ suite คือสิ่งที่ทำให้ไฟล์นี้แดง ไม่ใช่โค้ดของเรา

**หลักที่ใช้เลือกทุกข้อ:** ทำ **สิ่งที่ vitest ทำจริง** ไม่ใช่ hack ให้ test ผ่าน — สามรอบที่ผ่านมา
ทุก fix ที่เลียนแบบกลไกจริง (jsdom in host, automock ตาม `@vitest/mocker`, fake timers ที่ host)
ปิดได้หลายไฟล์พร้อมกันโดยไม่มี green→red ส่วนทางลัด (realm reuse, arm ข้าม `used`, Proxy automock)
วัดแล้วว่าแค่ย้ายความล้มเหลว (`parity.md` §2)

| # | งาน | ได้อะไร | หลักฐาน | ความเสี่ยง |
|---|---|---|---|---|
| A1 | **pipeline build → run** (เริ่มรัน chunk แรกระหว่างที่ build chunk ถัดไป) | wall ลดลงสูงสุดเท่ากับเวลา build (141–163 s) | §2.1 | **ต่ำ**: byte ของ bundle เหมือนเดิม verdict จึงไม่เปลี่ยน |
| A2 | fair benchmark (workers=14 เท่า vitest, 3 รอบ, เครื่องว่าง) | ตัวเลขที่อ้างได้ | §2.2 | ไม่มี |
| B3 | heap ของ suite 512 → 1024 MB (หรือ retry เมื่อ `killed (heap)`) | **Settings** | §5 | ต่ำ |
| B1 | compile svelte `dev:true` + หา hop ที่สอง | memoryPage, jobsTab, capabilityLoad (+teamModels?) | §3 | กลาง |
| B2 | bisect deskIsolation ภายในไฟล์ | deskIsolation | §4 | ต่ำ |
| B4 | epoch bundle สำหรับ `import()` หลัง `vi.resetModules` (10 ไฟล์) | explorerViews | §6 | กลาง |
| A3 | prebundle `node_modules` แยกเป็น vendor chunk เดียว (split เฉพาะ vendor) | build เร็วขึ้น + code cache เริ่ม hit | §2.3 | กลาง |

**ลำดับ:** A1 → A2 → B3 → B1 → B2 → B4 → A3 · เหตุผล: A1 ได้มากสุดและไม่แตะ semantics; A2 ต้องมาก่อน
การอ้างตัวเลขใด ๆ; B3 เป็นการตัดสินใจเดียว ปิดได้ 1 ไฟล์; B1 ปิดได้มากสุดต่อ change; B4 ต้องมาก่อน A3
เพราะ layout ของ chunk เปลี่ยนผลของ `vi.resetModules` ได้ทั้งสองทาง (§1, §6)

## 1. ตัวเลขใหม่ที่วัดตอนเขียนเอกสารนี้

ทุกรันเป็น `bin\aetox-rt-tools.exe` ตัวเดียวกับ `parity.md` (ไม่ rebuild), `--workers=8 --dom=auto`,
grant เดียวกัน, corpus 592 ไฟล์, parity เทียบกับ `window-vitest.json` ของ window 09:09
**เครื่องไม่ว่าง:** Roblox กิน CPU มากที่สุดในเครื่องตลอดทั้งช่วง — ใช้ตัวเลขชุดนี้เป็น
**สัดส่วน** (build/loop) ไม่ใช่ wall เทียบกับ vitest

| run | env | build | loop | wall | ผ่าน/ล้ม | differing | peak RSS |
|---|---|--:|--:|--:|--:|--:|--:|
| base | `AETOX_TIMING=1` | **163.1 s** | 208.1 s | 371.2 s | 538 / 54 | 12 (7 เดิม + 5 `killed (timeout)` จากโหลดเครื่อง) | 612 MB |
| split | `+ AETOX_SPLITTING=1` | **140.6 s** | **152.7 s** | 293.4 s | 541 / 51 | 9 | 691 MB |

- **split, differing 9 =** 7 เดิม **− explorerViews** (เขียว!) **+ editorGitFormat, roomInspector**
  (สองตัวนี้ `entry.go:259-270` บันทึกไว้แล้วว่าเป็น import cycle) **+ bootSplash**
  (`Cannot read properties of undefined (reading 'mock')` — อาการเดียวกัน: binding ข้าม chunk ยังเป็น undefined)
- explorerViews เขียวเมื่อ split เป็นเบาะแสของ B4: เมื่อ `explorer.svelte` อยู่คนละ chunk กับ
  `rooms/code.ts` guard `used` ของ arm ก็ไม่ติด — ยังไม่ได้พิสูจน์ จดไว้ให้ §6
- Settings แยกไฟล์ (`--workers=1`): vitest `103 passed | 24 skipped`, 38.87 s, node ตัวใหญ่สุด **1,946 MB**
  working set · เรา `ok:true skipped:24`, 26.6 s, `peak_rss_mb` **1,119** ที่ `--max-heap=1024MB`
- `.aetox-rt\tmp\tests-batch\` ของ corpus มี **6,957** directory (หนึ่งต่อ pid ไม่เคยลบ,
  `main.go:731`) — ไม่ใช่ความถูกต้อง แต่ทุกครั้งที่ scan directory นี้ Defender ก็ต้องเดินผ่านด้วย

ไฟล์ดิบ: `run-base.{ndjson,err}`, `run-split.{ndjson,err}`, `vitest-settings.txt` ใน scratchpad ของ session นี้
(ไม่ commit; คำสั่งอยู่ใน §9)

## 2. Speed track

### 2.1 A1 — pipeline build → run

**ตอนนี้:** `main.go` build ทุก chunk (ทีละ 8 entry, ~72 รอบ esbuild) ให้เสร็จ **ก่อน** แล้วค่อยเปิด
worker pool ระหว่าง build worker 8 ตัวว่างทั้งหมด และระหว่าง loop esbuild ก็ว่าง

**ข้อเสนอ:** ให้ build เป็น producer ป้อน `prebuilt[f]` ทีละ chunk ผ่าน channel และให้ worker
เริ่มหยิบไฟล์ที่ build เสร็จแล้วทันที (ไฟล์ที่มี `vi.mock` ไม่อยู่ใน batch อยู่แล้ว `main.go:700-704`
หยิบได้ตั้งแต่วินาทีแรก)

**ทำไมถึงคุ้ม:**

| | ค่า |
|---|---|
| ขอบล่างของ wall ถ้าซ้อนกันได้สนิท | `max(build, loop)` ≈ **153–208 s** (จาก §1) |
| ตอนนี้ | `build + loop` = 293–371 s |
| vitest ใน window เดียวกัน | 197.8 s |

ของจริงจะอยู่ระหว่างสองค่านี้ เพราะ build กับ worker ต้องแย่ง 16 cores กัน — แต่ใน window ของ
`parity.md` §0.4 เครื่อง busy แค่ 41% ที่ +63 s ของ run เรา (ช่วงที่ยังเป็น build) จึงยังมี CPU ว่างให้ซ้อน
**ทำไมความเสี่ยงต่ำ:** bundle ที่แต่ละไฟล์ได้เป็น byte เดิม ต่างแค่เวลาที่เริ่มรัน parity จึงต้องได้ 7
เหมือนเดิม ถ้าไม่ได้แปลว่ามี race และเป็น bug ที่ต้องหาอยู่แล้ว · gate: differing ไม่เปลี่ยน, 3 รอบ
**หลักฐานภายนอก:** vitest บอกเองว่า cost หลักของมันคือ isolation และ transform ต่อไฟล์
ซึ่งมันจ่ายใน worker ขณะที่ test วิ่ง [vitest performance] ส่วน Bun cache transpiled source + bytecode
ไว้ระดับ process แล้ว share ข้ามไฟล์ [Bun parallel] — ทั้งคู่ไม่มีช่วงไหนที่ worker นั่งรอ build

### 2.2 A2 — fair benchmark ก่อนอ้างตัวเลข

1.29× ของวันนี้เทียบ 8 workers กับ 14 forks (`parity.md:41-42`) และรอบนี้เครื่องก็ไม่ว่าง (§1)
ข้อเสนอ: `window-parity.ps1` รันสลับ vitest/เรา **3 คู่** ที่ `--workers=14` ปิด Roblox,
บันทึก Defender ทั้งสองฝั่ง แล้วรายงาน median — ทำก่อนและหลัง A1

### 2.3 A3 — vendor chunk: split เฉพาะส่วนที่ไม่มี cycle

**ปัญหาที่ต้องแก้:** bundle ~7.9 MB ต่อไฟล์ (`d02ca4e`) ส่วนใหญ่เป็นโค้ดชุดเดียวกัน (svelte runtime,
`@testing-library/*` และ package อื่นใน `node_modules`) แต่เพราะทุกไฟล์เป็น source คนละก้อน **code cache ของ host
(`rust/src/codecache.rs`) จึงไม่เคย hit** — key คือ content ของ source (`codecache.rs:9-12`) และ bundle ของแต่ละไฟล์ไม่ซ้ำกัน
ทุกไฟล์จึงเป็น miss แล้วเขียน entry ใหม่ทับ CEILING 256 MB (`:33`) ไปเรื่อย ๆ

**หลักฐานว่า split ช่วย:** §1 — loop **208 → 153 s (−27%)**, build 163 → 141 s, peak runner
RSS 713 → 496 MB ตรงกับที่ `entry.go:263` เคยวัดไว้ ("a fifth of a DOM corpus's wall")
**หลักฐานว่า split ทั้ง graph ใช้ไม่ได้:** 3 ไฟล์ green→red จาก import cycle ของ app (§1)

**ข้อเสนอ:** split **เฉพาะ `node_modules`** — prebundle vendor ครั้งเดียวต่อ run (แบบเดียวกับ
`optimizeDeps` ของ Vite) แล้วให้ test bundle import vendor แบบ external · vendor ไม่ import app
code เลย จึงไม่มี cycle ข้าม boundary — ต่างจาก splitting ของ esbuild ที่ตัด chunk ตรงไหนก็ได้
· vendor chunk เป็น source เดียวกันทุกไฟล์ → code cache hit ตั้งแต่ไฟล์ที่สองของแต่ละ host

**ต้องพิสูจน์ก่อน:** (1) ขนาดจริงของส่วน vendor (`Metafile:true` มีอยู่แล้ว อ่าน `inputs` ได้เลย)
(2) svelte runtime ต้องเป็น instance เดียวต่อ realm อยู่แล้ว — vendor chunk ทำให้เป็นแบบนั้นตามธรรมชาติ
(3) `vi.mock` ของ package ใน `node_modules` ต้องยังจับได้ —
ไฟล์ที่มี `vi.mock` ไม่ได้อยู่ใน batch อยู่แล้ว จึงเริ่มจาก batch อย่างเดียวได้

**วัด 2026-12-14 แล้ว (ข้อ (1) ตอบแล้ว — `docs/notes/2026-12-14-settings-and-the-wall.md` §3):** bundle
ที่ใหญ่สุดของ corpus 20.6 MB แยกเป็น locales 3.5 MB · component ที่ compile แล้ว ~5 MB ·
`node_modules` 4.1 MB — vendor เป็น ~20% ของไบต์ ตัดได้ไม่เกินหนึ่งในห้าของงานต่อไฟล์ ขณะที่ช่องว่าง
ที่ 14 workers คือ 62 s จาก 372 s (§2 ของ note เดียวกัน) A3 ยังไม่ควรลงมือจนกว่าจะเป็นงาน module-graph:
ให้ host โหลด module ที่ test import แล้ว cache ตาม content (`rust/src/codecache.rs` ทำอยู่แล้ว)
แทนการ compile ~20 MB ต่อไฟล์ 592 ครั้ง

## 3. B1 — timing family: compile `dev:true` แล้วหา hop ที่สอง

**ข้อเสนอ:** เปิด `dev:true` ใน `internal/bundle/transform.mjs` (flag มีอยู่แล้ว ไม่มีใครตั้ง,
`round3:76-81`) + `esm-env` condition `development` **พร้อมกัน** แต่ **ไม่ merge** จนกว่า deckPick กับ
teamSettings จะกลับมาเขียว โดยหา hop ที่สองด้วยเครื่องมือเดียวกับที่ปิด memChain

**ทำไมถึงเป็นทางที่ถูก (หลักฐาน):**

| หลักฐาน | ที่มา |
|---|---|
| vitest compile component เป็น dev: project ใช้ `svelte()` default (`vite.config.ts:110`) และ vite-plugin-svelte ตั้ง `dev` = ไม่ใช่ production build; mode ของ vitest คือ `test` | `round3:43-89` |
| Bun ก็ถือว่า test = dev: `bun test` ตั้ง `NODE_ENV=test` และ `import.meta.env.DEV=true` | [Bun runtime behavior] |
| พอเปิด dev, timeline ของ `memChain` ตรงกับ vitest **ทุก drain** (`h5 E … h6 F … h8 E` ทั้งสอง runner) และ 3 ไฟล์เขียว | `round3:83-89` |
| deckPick / teamSettings ที่แดงขึ้นมา **เขียวเมื่อรัน test ที่ล้มเดี่ยว ๆ** = state ที่ test ก่อนหน้าในไฟล์ทิ้งไว้ ไม่ใช่ dev mode ผิด | `round3:100-104` |
| teamModels แดงทั้งสองแบบ และ DOM ของเรา **ช้า** กว่า (`writer:N`) — ทิศตรงข้ามกับ 3 ไฟล์แรก จึงเป็น hop เดียวกันอีกด้าน | `round3:38,177-180` |

**วิธีทำ (ทีละ step มี gate):**

1. bundle dev mode บน branch `b1-dev-compile` · วัด corpus → ต้องได้ตัวเลขเดียวกับ round 3 (−3, +2)
   ถ้าไม่ได้ = environment เปลี่ยน หยุดและบันทึก
2. **diary diff ระหว่าง test:** ใน deckPick ให้ probe จด per-drain timeline ตั้งแต่ `afterEach`
   ของ test ก่อนหน้า (cleanup ของ `@testing-library/svelte`, unmount, `flushSync`) ถึง assertion ที่ล้ม
   ทั้งสอง runner แล้วหา **drain แรกที่ต่าง** — เครื่องมือนี้คือสิ่งที่ปิด memChain มาแล้ว
3. สมมติฐานแรกที่ต้องทดสอบ (จาก round 3): `Batch.#decrement`/`defer_effects`
   (`svelte/src/internal/client/reactivity/batch.js:830-853`) ต่อคิว microtask ที่สองก่อน commit
   และ path `infinite_loop_guard` ที่มีเฉพาะ dev วิ่งข้างใน — ถ้า hook order ของ `afterEach` เราเร็วกว่า
   vitest หนึ่ง tick, effect ที่ค้างจาก test ก่อนจะ commit **หลัง** cleanup ซึ่งตรงกับอาการ
   "state ที่ test ก่อนทิ้งไว้"
4. merge เมื่อ: differing ≤ 4 (−3), `vitest-green-we-red = 0`, gate 17/17, ไม่มี flake ใหม่ใน 3 รอบ

**ทางที่ไม่ควรทำ:** ใส่ `await` / `queueMicrotask` เพิ่มใน shim ให้ตรงเฉพาะไฟล์ — ทำให้ตรงไฟล์หนึ่งแต่
ขยับ hop ของไฟล์อื่น (เหมือนที่ dev mode ขยับ deckPick) โดยไม่มีเหตุผลจากกลไกจริงรองรับ

## 4. B2 — deskIsolation: bisect ภายในไฟล์ก่อนสรุปว่าเป็นของ repo Aetox

**ข้อเสนอ:** เลิกจัด deskIsolation เป็น "ต้องแก้ใน repo Aetox" (`parity.md` ตาราง §5) เพราะ
**vitest ผ่านไฟล์นี้บน fixture เดียวกัน** — ความต่างจึงยังอยู่ฝั่งเรา

**หลักฐาน:** probe ของ save path ให้ JSON เดียวกัน byte for byte ทั้งสอง runner (`round3:40`) แปลว่า store
ถูก ที่เหลือคือ **ลำดับ** ของสิ่งที่ fixture ทำ (`bindDeskProject`, `flushStream`, `routeDeskEvent`) —
หน้าตาเดียวกับตระกูล B1

**วิธีทำ:** ตัด test ที่ล้มออกมา แล้วรันสะสม test ก่อนหน้าทีละตัว (`it.only` + prefix) จนเจอตัวที่ทำให้ล้ม
(log₂ ของจำนวน test ≈ 4 รอบ ไฟล์ละ ~2 s) · ถ้าเจอว่าเป็น hop เดียวกับ B1 → รวมเข้า B1 ·
ถ้าไม่ใช่ → ได้ test เล็กที่สุดที่ทำซ้ำได้สำหรับรอบต่อไป ราคา: ต่ำ, ไม่แตะโค้ด runtime

## 5. B3 — Settings: ไม่ได้ leak, เพดาน 512 MB คือต้นเหตุ

**วัดแล้วในเอกสารนี้** (ไฟล์เดียว, `--workers=1`/`--maxWorkers=1`):

| | vitest 4.1.12 | aetox-rt |
|---|---|---|
| ผล | `103 passed \| 24 skipped (127)` | `ok:true skipped:24` |
| เวลา | 38.87 s (transform 14.11 s, import 13.98 s, tests 21.52 s) | **26.6 s** |
| memory | node ตัวใหญ่สุด **1,946 MB** working set | `peak_rss_mb` **1,119** |
| heap ที่ต้องใช้ | default ของ Node (ไม่มีเพดานที่ตั้งเอง) | ผ่านที่ 768/1024 MB, ตายที่ 512/640 MB (`round3:150-155`) |

**สรุป:** ไม่ใช่การรั่วของเรา — vitest เองใช้มากกว่าเรา ~74% กับไฟล์นี้ และเราเร็วกว่า 1.46×
(แก้ข้อความ "1 test" ใน `round3:152`: ไฟล์นี้รัน 103 tests, ข้าม 24 — `ok:true skipped:24` ตรงกับ vitest)

**ข้อเสนอ (เลือกหนึ่ง):**

1. **(แนะนำ)** heap ของ suite 512 → **1024 MB** · หลักฐาน: Node เองไม่มีเพดาน 512 MB และ
   vitest ใช้เกือบ 2 GB กับไฟล์นี้ · ต้นทุน: peak ของ host ที่รัน Settings ขึ้นไป ~1.1 GB — gate
   "peak RSS ≤ 800 MB" ต้องเปลี่ยนเป็น **"tree peak ≤ tree peak ของ vitest ใน window เดียวกัน"**
   (วันนี้ 2,226 vs 5,240 MB) ซึ่งเทียบสิ่งเดียวกันได้จริงกว่าการเทียบ host เดียว
2. ถ้าต้องการคง gate 800 MB ไว้: retry ครั้งเดียวด้วย heap 1024 MB เฉพาะไฟล์ที่ได้ `killed (heap)`
   และรายงานแยกเป็น `retried_heap` ไม่ซ่อน — ต้นทุนคือ ~27 s ต่อ retry และ plumbing heap ต่อไฟล์
   (`SuiteOptions.HeapMB` ตอนนี้เป็นค่าต่อ suite, `internal/tests/tests.go:152`)

## 6. B4 — explorerViews: bundle ที่สองต่อ "epoch" ของ `vi.resetModules` เฉพาะ 10 ไฟล์

**ปัญหา:** bundle มี instance เดียวต่อ module (`internal/bundle/reset.go:37-46`) แต่ vitest ให้คนที่
`import()` หลัง reset ได้ **instance ที่สอง** ขณะที่ importer เดิมถือของเดิม
(probe: vitest `fresh=icons same=false`, ours `fresh=list same=true`, `round3:126-129`)

**ข้อเสนอ (ใหม่ ไม่อยู่ในสองทางเลือกของ round 3):** สร้าง bundle ที่สอง — "epoch bundle" — ที่ entry
คือ target ของ `await import(...)` ที่ตามหลัง `vi.resetModules()` ในไฟล์นั้น แล้ว shim ให้ `import()`
หลัง reset ไปโหลด epoch bundle แทน instance ใน bundle หลัก

| | ทางเลือก round 3 (ก) per-module factory | ทางเลือก round 3 (ข) arm ข้าม `used` | **epoch bundle (เสนอ)** |
|---|---|---|---|
| semantics | ตรง vitest | ผิด: re-run in place แทน object ที่ mount อยู่ | ตรง vitest: importer เดิมถือของเดิม, `fresh` ได้ instance ใหม่ |
| ไฟล์ที่โดน transform | ทุก module ใน 592 ไฟล์ | 10 ไฟล์ | **10 ไฟล์** และเฉพาะ import หลัง reset |
| วัดแล้ว | — | avatarSettings 1 → 10 tests ล้ม (`round3:142`) | ยัง — §6.1 |

**หลักฐานว่า scope แคบจริง (นับใหม่ในเอกสารนี้):** ใน corpus มี **10 / 592** ไฟล์ที่เรียก `resetModules`
และ target หลัง reset ทุกตัวเป็น path ตรงที่อ่านได้จากโค้ด:

| ไฟล์ | reset | `await import` | target |
|---|--:|--:|---|
| explorerViews | 3 | 2 | `stores/explorer.svelte` |
| avatarSettings | 2 | 2 | `mascot/avatarPrefs.svelte` |
| machineLoadWatch | 2 | 8 | `StatusBar.svelte`, `awake`, `stores/attention.svelte`, `stores/machineLoad.svelte`, `mocks/wailsApp`, `@testing-library/svelte` |
| providerPins | 1 | 7 | `providerGroups.svelte` |
| audioDevices / bootSplash / companionWalk / guidePresets / mathArrives / teamPickLevel | 1–2 | 1–3 | store หรือ mock เดี่ยว |

machineLoadWatch เป็นตัวที่บอกว่า epoch bundle ต้องรวม **ทุก** target ของ epoch เดียวกันไว้ใน bundle
เดียว (component + `@testing-library/svelte` ต้องใช้ svelte runtime ชุดเดียวกัน)

**เบาะแสจาก run split (§1):** explorerViews **เขียว** และ bootSplash (หนึ่งใน 10 ไฟล์นี้) **แดง** เมื่อ
bundle ถูกตัดเป็น chunk — การที่โมดูลอยู่ chunk ไหนเปลี่ยนผลของ `vi.resetModules` ทั้งสองทาง
นี่ยืนยันว่ากลไก arm/`used` ในตอนนี้ขึ้นกับ layout ของ bundle ไม่ใช่ semantics — อีกเหตุผลที่จะเปลี่ยนไปใช้กลไกที่
ตรง vitest (instance ใหม่) และเป็นเหตุผลที่ A3 ต้องรันหลัง B4 หรือ gate 10 ไฟล์นี้แยกต่างหาก

### 6.1 สิ่งที่ต้องพิสูจน์ก่อนลงมือ (probe, ไม่แตะ corpus)

1. **host ต้องให้ instance ใหม่ต่อ epoch.** วันนี้ loader ตัด query ทิ้ง (`rust/src/loader.rs:406`)
   จึง `import('x.mjs?epoch=2')` ได้ของเดิม · Node key ESM cache ด้วย **URL เต็มรวม query** — ทางที่ถูกคือ
   แก้ host ให้ตรง Node (เป็น Node-compat fix อยู่แล้ว) ไม่ใช่เขียน bundle ซ้ำ N ไฟล์
2. **svelte runtime สองชุดใน realm เดียว:** store `.svelte.ts` ใน epoch bundle อ่าน `$state` ได้เองโดยไม่ต้อง
   แตะ runtime ชุดแรก — probe ด้วย explorerViews ก่อน แล้ว machineLoadWatch (ตัวที่ mount component)
3. **mocks ต้องตามไป:** `vi.mock` ของไฟล์ต้องใช้กับ epoch bundle ด้วย (vitest: reset ไม่ล้าง mock registry)
4. ถ้าผ่านทั้งสาม → ถอด arm/`used` ออกได้ทั้งชุด (กลไกเดียวที่ตรง vitest แทนสองกลไก) · gate:
   10 ไฟล์ต้องได้ verdict เดิมหรือดีขึ้น และ corpus `vitest-green-we-red = 0`

## 7. สิ่งที่เสนอว่า **ไม่** ทำ (มีตัวเลขแล้วว่าแย่)

| ทาง | ทำไม | ที่มา |
|---|---|---|
| realm reuse (jsdom เดียวต่อ host) | ประหยัด ~7 s แต่ RSS 483 → 1,755 MB และ timeout ใหม่ 2 ไฟล์ | `reset-modules:156-176` |
| arm ข้าม `used` | avatarSettings 1 → 10 tests ล้ม | `round3:142` |
| เปิด `AETOX_SPLITTING` ทั้ง graph | import cycle ของ app ทำ editorGitFormat, roomInspector แดง | `internal/bundle/entry.go:259-270` |
| isolation แบบ Node `none` / Bun default (share registry ข้ามไฟล์) | state รั่วข้ามไฟล์ = verdict ไม่ตรง vitest ซึ่งเป็นเกณฑ์ของงานนี้ | [Node isolation], [Bun mocks] |

## 8. การตัดสินใจที่ต้องให้เจ้าของเลือก

1. **เกณฑ์ speed:** ใช้ "wall ≤ vitest **ที่ worker เท่ากัน**, median 3 คู่" (A2) แทนตัวเลขดิบ 8 vs 14
2. ~~**เกณฑ์ RAM (B3)**~~ — **ตัดสินแล้ว 2026-12-14:** "tree peak ≤ vitest ใน window เดียวกัน" และ heap
   ของ suite 1024 MB (`docs/adr/0004-ram-gate-is-tree-peak-vs-vitest.md`, วัดด้วย `bench/window.ps1`)
3. **B1 merge rule:** ยอมให้ branch แดงชั่วคราว **ระหว่างพัฒนา** (ไม่ merge จนกว่า green→red = 0)

## 9. คำสั่งที่ใช้วัด §1

```
cd D:\Aetox\Aetox\desktop\frontend
$env:AETOX_TEST_GRANT='D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile'
$env:AETOX_TIMING='1'                      # พิมพ์ "timing test-batch build=… ms loop=… ms wall=… ms" (build กับ loop ซ้อนกัน: wall คือตัวที่เทียบ)
D:\Aetox\aetox-runtime\bin\aetox-rt-tools.exe test --workers=8 --dom=auto --json --include=*.test.ts src\test
$env:AETOX_SPLITTING='1'                   # รอบ split: คำสั่งเดียวกัน
node D:\Aetox\aetox-runtime\bench\parity.mjs --ours=<ndjson> --vitest=D:\Aetox\aetox-runtime\.aetox-rt\tmp\window-vitest.json
node node_modules\vitest\vitest.mjs run src/test/Settings.test.ts --maxWorkers=1     # + sampler working set
D:\Aetox\aetox-runtime\bin\aetox-rt-tools.exe test --workers=1 --dom=auto --max-heap=1024MB --timeout=180s src\test\Settings.test.ts
```

## 10. ผลหลังทำ A1 (2026-12-14, branch `shim-gaps`)

A1 ทำแล้ว — `cmd/aetox-rt/main.go`: การ build เป็น goroutine ที่ส่งงานเข้า worker pool ทีละ chunk ที่เขียนเสร็จ
(`jobs` เป็นทั้งคิวและลำดับความพร้อม; ไฟล์ที่ batch สร้างไม่ได้ส่งออกก่อน, chunk ที่ล้มให้ไฟล์นั้นสร้างเองต่อจากจุดนั้น)

| run | build | loop | wall | ผ่าน/ล้ม | differing | ไฟล์ดิบ |
|---|--:|--:|--:|--:|--:|---|
| 1 | 156.1 s | 230.3 s | **230.3 s** | 543 / 49 | 7 (6 ตัวเดิม + `brainSources` flake) | `.aetox-rt/tmp/a1-after.ndjson` |
| 2 | 154.7 s | 239.5 s | **239.5 s** | 544 / 48 | 6 (ชุดเดิมล้วน) | `.aetox-rt/tmp/a1-run2.ndjson` |

ก่อน A1 wall = build + loop (256.0 s ในหน้าต่าง vitest 09:09, 371.2 s ใน run §1) · หลัง A1 wall = loop เพราะ build ถูกซ่อน
ทั้งก้อน — 156 s ของ pass ไม่ปรากฏใน wall อีก · ทั้งสองรันใช้ `--timeout=180s` จึงไม่เทียบตรงกับ §1 ที่ใช้ default
(`Settings` ถูก kill ที่ 30 s ในนั้น): เทียบรายไฟล์กับ vitest แล้วเหลือ 6 ตัวเดิมพอดี ไม่มี green→red ใหม่

- `brainSources` เป็น flake ที่จดไว้แล้ว (`docs/notes/2026-12-14-parity.md:158`) — ผ่าน 3/3 เมื่อรันเดี่ยว
- run 2 วัดขณะ helper รัน `deskIsolation` bisect อยู่ จึงช้ากว่า run 1 อยู่ ~9 s — ใช้เป็นตัวเลข provisional
  จนกว่า A2 (windows เท่ากัน, 3 คู่) จะให้ median

## 11. A2 — เทียบที่ worker เท่ากัน (bench/pairs.ps1, 2026-12-14)

สลับ vitest → เรา ทุกคู่, สุ่มตัวอย่าง tree ทั้งสองฝั่งด้วย `bench/sampled.ps1` ตัวเดียวกับ `bench/window.ps1`,
`--timeout=180s` ทั้งคู่, corpus เดียวกัน 592 ไฟล์

| workers | vitest | เรา | ratio | tree vitest | tree เรา | อ้าง |
|---|--:|--:|--:|--:|--:|---|
| 14 (3 คู่, median) | **188.5 s** (189.1 / 188.5 / 184.4) | **255.5 s** (288.7 / 255.5 / 253.3) | **1.36×** | 5,369 MB | 3,580 MB | `.aetox-rt/tmp/pairs/` |
| 8 (1 คู่) | 258.3 s | 268.9 s | **1.04×** | 4,364 MB | 2,373 MB | `.aetox-rt/tmp/a2-pairs8.log` |
| 14, ไบนารีก่อน A1 | — | 283.0 s (build 165.8 + loop 117.2) | — | 1,114 MB (host peak) | — | `.aetox-rt/tmp/before14.err` |

อ่านได้สามข้อ:

1. **A1 ที่ 14 workers: 283.0 → 253–255 s (−10%)** ไม่ใช่ −156 s อย่างที่ §2.1 คาดไว้: ขอบล่าง `max(build, loop)`
   ใช้ได้เมื่อมีคอร์ว่าง ถ้าไม่มี build จะยืดออกเมื่อรันข้าง host 14 ตัว — งานรวมเท่าเดิมถูกบีบลงหน้าต่างเดียว
2. **เรา scale 8 → 14 ได้แย่** (268.9 → 255.5, −5%) ขณะที่ vitest ไปได้ (258.3 → 188.5, −27%) เพราะ wall ของเราตอนนี้
   ขึ้นกับ build (156–166 s) ไม่ใช่ loop — ที่ 8 workers build ซ่อนใน loop 230–269 s ได้ทั้งก้อน
3. RAM gate ผ่านทั้งสองจำนวน worker (tree เราน้อยกว่า vitest ครึ่งหนึ่ง)

ทางที่ทำให้ wall ลดต่อ: build ให้ถูกลง (A3 vendor chunk + code cache) ไม่ใช่เพิ่ม worker — และถ้าจะเพิ่ม worker
ต้องทำให้ build ไม่แย่งคอร์กับ host (เช่น จำกัด concurrency ของ build ช่วงต้น) ซึ่งยังไม่ได้วัด

## 12. B2 — deskIsolation: ปิดแล้ว สาเหตุคือลำดับ test ใน shim

ไม่ใช่ store (probe เดิม byte เท่ากัน) และไม่ใช่ fixture — **ตัวรันของเรารัน test ที่ประกาศที่ระดับไฟล์
ก่อน test ของ `describe` เสมอ**: `rust/src/js/vitest.js:1793-1856` รัน `suite.tests` ทั้งก้อน (`:1798`)
แล้วค่อยไล่ `suite.children` (`:1854`) ขณะที่ vitest รักษาลำดับที่ประกาศไว้ใน `suite.tasks`

หลักฐาน (helper bisect ในสำเนา corpus, `--workers=1`):

- `deskIsolation.test.ts` มี 22 test; ตัวที่ 21 และ 22 ประกาศที่ระดับไฟล์ (คอลัมน์ 0) หลัง `describe` ตัวเดียวของไฟล์
- prefix 1–20 ผ่าน, 1–21 ล้ม · `{21}` เดี่ยวผ่าน, `{1,21}` ล้ม, `{2,21}` ผ่าน → ตัวที่ 21 คือตัวทิ้ง state
- ตัวที่ 21 เรียก `removeWorkbenchState('viewing')` ซึ่งใส่ `'viewing'` ลง `removedSessions` (ไม่มีใครลบออก)
  แล้ว `saveWorkbenchSnapshot` return ก่อนบันทึก (`workbench.svelte.ts:2224, 2477, 2282`) → test 1 อ่าน `saved('viewing')` ได้ `{"tabs":[]}`

ขั้นต่อไป (ยังไม่ทำ): ให้ shim เก็บลำดับงานเป็นลิสต์เดียวตามที่ประกาศ (แบบ `suite.tasks` ของ vitest) แล้วรันตามลิสต์นั้น
— กระทบ `runSuite:1798/1854`, `interpretModes:1758-1760`, `someTasksAreOnly`, `skipAll`, `todoAll`
ต้องบิลด์ host ใหม่ (`verify/build-windows.ps1`) และ gate ด้วย differing ทั้ง corpus ไม่ให้เกิน 6

## Sources

- [Bun parallel] https://bun.com/docs/test/parallel
- [Bun runtime behavior] https://bun.sh/docs/test/runtime-behavior
- [Bun mocks] https://bun.com/docs/test/mocks
- [vitest performance] https://vitest.dev/guide/improving-performance
- [vitest pool] https://vitest.dev/config/pool
- [Node isolation] https://www.stanza.dev/courses/nodejs-testing/nodejs-testing-scale/nodejs-testing-isolation
