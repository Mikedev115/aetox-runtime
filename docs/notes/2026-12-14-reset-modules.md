# vi.resetModules: สองชั้นที่ต้องล้าง และโมดูลที่ล้างไม่ได้

`vi.resetModules()` เดิมโยน error บอกว่า runtime ประเมิน module graph ของไฟล์หนึ่งครั้งเดียว
รอบนี้ทำให้มันทำงานจริงทั้งสองเส้นทางที่ไฟล์เทสต์วิ่งผ่าน — และเจอว่าชั้นที่ brief สมมติไว้ (module
registry ฝั่ง host) **ไม่ใช่ชั้นที่ตัดสิน** สำหรับไฟล์เทสต์ เพราะไฟล์เทสต์ถูก bundle

## 1. vitest 4.1.12 ทำอะไร (อ่านจาก source ใน `node_modules`)

- `vitest/dist/chunks/utils.BX5Fg8C4.js:29-43` — `resetModules(modules, resetMocks = false)`
  ไล่ `modules.idToModuleMap` แล้วตั้ง `node.promise = undefined`, `node.exports = undefined`,
  `node.evaluated = false`, `node.importers.clear()`; ข้าม node ที่ path เข้า `/\/vitest\/dist\//`,
  `/vitest-virtual-\w+\/dist/`, `/@vitest\/dist/` และ (เมื่อ `resetMocks` เป็น false) `/^mock:/`
- `vitest/dist/chunks/test.DNmyFkvJ.js:3654-3657` — `resetModules() { resetModules(state().evaluatedModules); return utils }`
  ⇒ **synchronous** และคืน api object ตัวมันเอง (`vi`) ไม่ใช่ Promise — ต่อ chain ได้
  (คู่กับ `dynamicImportSettled()` ที่เป็น async แยกต่างหาก `:3658-3660`)
- `vitest/dist/module-evaluator.js:70-83` — module ที่ externalize ไว้โหลดด้วย `import(file)` ของ
  Node เอง ⇒ ตัว `import()` นั้นมาจาก cache ของ Node ซึ่ง reset ไม่แตะ; หลัง reset การ import
  package เดิมจึงได้ namespace เดิม ไม่ถูกประเมินใหม่
- ผลที่ไฟล์เทสต์เห็น: `await import('./m')` หลัง reset = **namespace ใหม่ + top level รันซ้ำ**
  ส่วน module ที่ import ไปก่อนหน้าแล้วยังถือ namespace เก่าของมันอยู่ (ไม่ถูกแทนที่)

## 2. ชั้นที่หนึ่ง: ตาราง module ของ host (`rust/src/module.rs`)

ตารางเดิม `host.rs:582` `modules: RefCell<HashMap<PathBuf, v8::Global<v8::Module>>>` คือที่ที่
ตัดสิน "รันครั้งเดียว" (`module.rs` cache hit `:129`, instance lookup `:998`, iterate `:1138-1149`)

`module::reset_project_modules()` (`rust/src/module.rs:1193`) ลบ entry ของไฟล์ในโปรเจกต์ แล้วคืน
**จำนวนที่ลบ** ผ่าน native `__aetox.modulesReset` (`rust/src/native.rs:4123`, ลงทะเบียน
`:6616`, external reference `:6778`, ชื่อใน `snapshot.rs:133`) สิ่งที่เก็บไว้
(`keeps_module`, `:1208`):

| เก็บ | เพราะ |
|---|---|
| `builtin:` | คือ `node:*` ของ runtime เอง — `import('node:fs')` ต้องได้ module เดิมหลัง reset |
| entry ของ job | กำลัง evaluate อยู่ และ module ที่กำลังรันจะถูกประเมินซ้ำจากข้างในไม่ได้ (`host.rs:565` `entry_file`) |
| ใต้ `node_modules` / store | vitest ไม่แตะ cache ของ Node ⇒ package ที่นั่นก็ไม่ถูกประเมินใหม่ที่นี่ |
| นอก cwd ของ job | ไฟล์ที่ loader ได้รับอนุญาตจากที่อื่น (AETOX_TEST_GRANT) ไม่ใช่ไฟล์ของโปรเจกต์ |

เทียบ path ต้องเทียบแบบ Windows ไม่ใช่ byte (`under` `:1233`, `same_component` `:1257`):
`fs::canonicalize` คืน `\\?\D:\…` แต่ key ของ loader คือ `D:\…` ที่ต่อจาก cwd — รอบแรกที่เทียบ
ด้วย `starts_with` เฉย ๆ ได้ `dropped 0` แล้วเทสต์ยังเห็น state เก่า

วัดแล้ว: กราฟ 3 ไฟล์ (`a→b→c`, entry เป็นไฟล์ที่สี่) ⇒ `modulesReset()` คืน **3** และ import ซ้ำ
ได้ namespace ใหม่ (`same: false`)

## 3. ชั้นที่สอง: bundle ของไฟล์เทสต์ (`internal/bundle/reset.go`)

เส้นทาง `test` (ทั้ง `cmd/aetox-rt` batch และ `internal/tests`) **bundle ไฟล์เทสต์ด้วย esbuild**
(`internal/bundle/entry.go` `BuildEntries`/`BuildEntry`) ⇒ module ของไฟล์เทสต์ไม่เคยอยู่ในตาราง
ของ host เลย มันคือ closure ของ esbuild ใน realm:

```js
var __esm = (fn, res, err) => function __init() { ... fn = 0 ... };
const m = await import('./state.ts')   // ⇒ Promise.resolve().then(() => (init_state(), state_exports))
```

`fn = 0` คือ "โมดูลนี้รันแล้ว" ทั้งหมด — `init_state()` ครั้งที่สองคืน exports เดิม ชั้น host จึง
`dropped` ได้แต่ไม่มีผลกับเทสต์ (วัดแล้ว: `dropped: 1` แต่ `boots` ยังเป็น 1)

`arm_resets` เขียน helper ใหม่ให้เก็บ initializer ไว้ (`reset.go:67`) แล้วลงทะเบียน "arm" ต่อโมดูล
ไว้ที่ `globalThis.__aetoxBundleInits`; `vi.resetModules()` (`rust/src/js/vitest.js:1165`) เรียก
arm ทุกตัว แล้ว `init_x()` ครั้งถัดไปรัน top level ของไฟล์นั้นซ้ำ

**โมดูลที่ถูกกันไว้** (`reset.go:99` และ comment หัวไฟล์): โมดูลที่ initializer ของมันถูกเรียกจาก
ใน body ของโมดูลอื่นมาแล้ว (`init_a()` เรียก `init_b()`) จะไม่ถูก arm — bundle มี instance เดียว
ต่อโมดูล การรันซ้ำในที่เดิมจึงแทน object ที่ component ที่ mount อยู่ถือไว้ วัดจาก avatarSettings:
รันซ้ำทุกโมดูล = **10 เทสต์ล้ม** (เดิมล้ม 1), กันตัวที่ถูกใช้แล้ว = **ผ่านทั้งไฟล์** ส่วน vitest
ไม่เจอปัญหานี้เพราะคนที่ import ไปแล้วถือ namespace เก่าไว้ ส่วนคน re-import ได้ตัวใหม่

## 4. ตัวเลข

| สิ่งที่วัด | ผล |
|---|---|
| `cargo build` (สอง pass, `verify/build-windows.ps1`) | ผ่าน, warning เดิม LNK4098 ตัวเดียว |
| `fixtures/vitest-api/reset-modules.test.ts` (`--workers=1`) | **ok, 4/4** (state 1 → reset → state 2, ไม่ reset = ตัวเดิม, คืน `vi`, `node:fs` เดิม) |
| `src/test/avatarSettings.test.ts` | **ok** (เดิมล้มที่ `vi.resetModules` แล้วตามด้วยสาขาทั้งหมด) |
| `src/test/providerPins.test.ts` | ล้มทั้ง 6 ด้วยเหตุอื่น: `vi.mock` จับด้วย **specifier string** (`internal/bundle/mocks.go:172-179` `bySpec[args.Path]`) แต่ `providerGroups.svelte.ts` import `'../../wailsjs/go/main/App'` ซึ่งมาถึงไฟล์เดียวกันทาง resolve alias (`aetox.config.json`) ⇒ ไม่ถูก mock, โมดูลได้ test double ตัวจริงที่ `LoadProviderPins` คืน `[]` |
| full corpus 592 ไฟล์ `--dom=auto --workers=8` | passed 498 / failed 94, **differing 51** (เดิม 59), `timeouts=0`, `killed=0`, wall 762.7 s |
| `go test ./internal/...` | ทุก package ok (รวม `internal/bundle` ที่มีเทสต์ใหม่ของ patch นี้) |
| `pwsh -File verify/windows.ps1` | **16/16 PASS** — 14 บรรทัดแรก PASS, F26/F27 SKIP ที่รอบแรกเพราะ `go test -timeout 40m ./...` ของ agent อีกตัวยังมีชีวิต (pid 2460) แล้ว PASS ทั้งคู่ที่ `-Only F26,F27` ในหน้าต่างเงียบหลังมันจบ (F26 startup ratio 0.43/1.24/0.35/1.65, F27 ai-smoke 5 บรรทัดเท่ากันทั้ง node/aetox-rt/bun) |

wall ไม่เทียบกับ 248.8 s ของ note ก่อน: เครื่องรอบนี้มี Roblox/Edge กิน CPU อยู่ตลอด 12 นาที
ที่รัน (`--workers=8` ได้ CPU ไม่เต็ม) — ตัวเลขที่เทียบได้คือ differing กับ pass/fail

corpus รอบนี้ 592 ไฟล์ไม่ใช่ 591: `src/test/browserKeepShown.test.ts` โผล่หลัง baseline ของ vitest
(13 ธ.ค. 23:30) จึงถูกจัดเข้า `missing-in-vitest` และไม่ถูกนับใน differing

## 5. ไฟล์ที่แก้

- `rust/src/module.rs` — `reset_project_modules` + `keeps_module`/`under`/`same_component`, ตั้ง `entry_file`
- `rust/src/host.rs` — `Job::entry_file`
- `rust/src/native.rs` — `cb_modules_reset`, `put!`, external reference
- `rust/src/snapshot.rs` — `modulesReset` ใน `BRIDGE_NAMES`
- `rust/src/js/vitest.js` — `vi.resetModules()` เรียก native + arm ของ bundle, คืน `vi`
- `internal/bundle/reset.go` (+`reset_test.go`), `internal/bundle/entry.go` — จุดที่ไฟล์ bundle ถูกเขียน
- `fixtures/vitest-api/reset-modules.test.ts`, `fixtures/vitest-api/reset-prefs.ts`

## 6. ความถอยของ wall: 248.8 s → 570 s อยู่ที่ "เขียนบันเดิลซ้ำ" ไม่ใช่ที่ wrapper

`arm_resets` (ข้อ 3) ถูกเขียนรอบแรกเป็น **อ่านไฟล์ที่ esbuild เพิ่งเขียน แล้วเขียนทับ** —
ต่อไฟล์เทสต์หนึ่งไฟล์คือ 7 MB อ่าน + 7 MB เขียน เพิ่มจากการเขียนของ esbuild เอง. บนเครื่องนี้
การเขียน+I/O หนึ่งรอบของไฟล์ 7.88 MB วัดได้ **660–1,110 ms** (`.aetox-rt/tmp/io-probe.ps1`,
copy+read 5 รอบ) เพราะ virus scanner อยู่ใน write path. ทั้งหมดนี้ยังไม่นับ regexp:

| ส่วนของ `armResets` | ต่อบันเดิล 7.9 MB | ต่อ 592 ไฟล์ |
|---|--:|--:|
| regexp เดิม (`(?m)^var (__esm\d*) = …`, 4 pass) | **183.8 ms** (45 MB/s) | 109 s |
| อ่านกลับ + เขียนทับ | **660–1,110 ms** | 390–657 s |
| byte scan ใหม่ (`bytes.Index`) | **1.16 ms** (7,098 MB/s) | 0.7 s |

`go test -bench` บนบันเดิลจริง: `BenchmarkOldRegexp` 183,783,500 ns/op · `BenchmarkArmResets`
1,164,860 ns/op. ⇒ ต้นเหตุคือ **สองเท่า I/O ต่อไฟล์ + regexp 45 MB/s** ไม่ใช่ตัว wrapper
ตอนรัน (`__aetoxCur` อ่านหนึ่งครั้งต่อ initializer, ~ns).

### 6.1 A/B หน้าต่างเดียวกัน — โค้ด ไม่ใช่เครื่อง

592 ไฟล์ `--workers=8 --dom=auto`, ไบนารีสองตัว build จาก worktree เดียวกัน (`.aetox-rt/wt-ab`):

| ไบนารี | wall_ms | stopwatch | ผ่าน / ล้ม | timeouts | peak RSS | busy_est ตอนรัน |
|---|--:|--:|--:|--:|--:|--:|
| HEAD ก่อนแก้ (`14663f1`) | **547,622** | 549.1 s | 512 / 80 | 0 | 485 MB | 26 % |
| HEAD หลังแก้ (รอบปิด, heap 512) | **256,380** | 261.4 s | **513 / 79** | 0 | 889 MB | 23 % |
| ต่าง | **−291,242 ms (−53.2 %)** | −287.7 s | +1 / −1 | 0 | +404 MB | |

ผลคู่แรกในหน้าต่างเดียวกันก่อนแก้เพดาน heap (256 MB): 264,098 ms · 512 ผ่าน · 475 MB — รอบนั้น
`agentMemorySettings` ตกด้วย heap crash ซึ่งเป็นเพดานที่ไม่พอ (ข้อ 7.1) ไม่ใช่ความเร็ว.
### 6.2 20 ไฟล์ `--workers=1` — แยกส่วน

| | step 4 `07e3f78` | HEAD ก่อนแก้ | HEAD หลังแก้ |
|---|--:|--:|--:|
| build (batch) ms | 2,503 | **17,685** | 2,495–2,637 |
| loop (host) ms | 42,638 | 40,270 | 41,122 |

⇒ ทั้ง 320 s อยู่ที่ **build** (batch) ไม่ใช่ host: 20 ไฟล์ 17.7 s → 2.5 s คือ 7 เท่า และ
ที่ 592 ไฟล์คือ ~450 s ที่หายไปจากการเขียนทับบันเดิล. loop ของ host เท่าเดิมทุกไบนารี
(jsdom install ต่อไฟล์ไม่เปลี่ยน).

## 7. สิ่งที่แก้

| ไฟล์ | อะไร |
|---|---|
| `internal/bundle/reset.go` | `armResets(src []byte) ([]byte, error)` — patch บน bytes ในหน่วยความจำ, หา helper ด้วย `bytes.Index` (1.16 ms/7.9 MB) แทน regexp; arm เก็บใน `__aetoxArms` ของ bundle เอง แล้วลงทะเบียนกับ shim **ครั้งเดียวต่อ bundle** (`globalThis.__aetoxBundleInits` เป็น list ของ list) แทนการแตะ global ต่อโมดูล; ตัด `arm.module` ที่ไม่มีใครอ่าน |
| `internal/bundle/entry.go` | `Write: false` ทั้ง `BuildEntry`/`BuildEntries` + `writeOutputs(res.OutputFiles)` — arm แล้วเขียนครั้งเดียว; esbuild ไม่เขียนเองแล้ว |
| `internal/bundle/reset_test.go` | เทสต์เดิมปรับกับ signature ใหม่ + นับ arm registration = 1 ต่อ bundle |
| `rust/src/js/vitest.js` | `vi.resetModules()` ไล่ list ของ list |
| `internal/tests/tests.go` | driver + dom.mjs เขียนลง **ไดเรกทอรีของ suite เอง** (`s<pid>-<n>`) — 8 worker เคยเขียน `runner.mjs`/`dom.mjs` ไฟล์เดียวกันพร้อมกัน ทำให้ได้ `installer.install is not a function` และ "printed no result" อย่างละหนึ่งไฟล์ในคอร์ปัสรอบหนึ่ง; heap ของ suite 256 → **512 MB** (ข้อ 7.1) |
| `fixtures/vitest-api/realm-leak-{a,b}.test.ts`, `realm-shared.ts` | fixture การรั่วข้ามไฟล์ (global / ตัวนับ module-level / fake timer) |

### 7.1 heap 256 → 512 MB

`agentMemorySettings` ใช้ ~277 MB ของการ render จริง ⇒ เพดาน 256 MB ฆ่ามันเป็นครั้งคราว
(`Fatal JavaScript out of memory: Reached heap limit`) — เห็นทั้งที่ HEAD ก่อนแก้และหลังแก้
ในหน้าต่างเดียวกัน. เพดานคือกัน job ที่ runaway ไม่ใช่กันไฟล์ที่ใช้ 277 MB จริง; `--max-heap`
ยังชนะเสมอ. หลังแก้: ไฟล์นี้ผ่าน 3/3 รอบเดี่ยว และคอร์ปัสเต็มผ่าน 513.

## 8. realm reuse (jsdom ครั้งเดียวต่อ host) — วัดแล้ว ไม่คุ้ม

brief ข้อ (ข) ขอให้ jsdom ถูก import ครั้งเดียวต่อ worker host. ทำจริงแล้ว (ไม่คอมมิต):
`stateful` realm ของ host + `drop_test_modules` (เก็บ `node_modules`/`builtin:`/นอก cwd,
ทิ้ง `builtin:vitest` และ entry) + snapshot/restore ของ global object ต่อ job. fixture รั่ว
2/2 ผ่าน (global, ตัวนับ module, fake clock ไม่ข้ามไฟล์) แต่ตัวเลข:

| การวัด | realm เดียวต่อ host | isolate ต่อไฟล์ |
|---|--:|--:|
| 20 ไฟล์ `--workers=1`, heap 768 | 44.2 s | 45.8 s |
| 20 ไฟล์, heap 384 + `low_memory_notification` | 79.0 s | 43.2 s |
| 592 ไฟล์ `--workers=8`, heap 768 | 291.5 s | **298.7 s** |
| peak RSS (592 ไฟล์) | **1,755 MB** | **483 MB** |
| ไฟล์ timeout ใหม่ | 2 (`subagentRail`, `textmate`) | 0 |

เหตุผล: บันเดิลของไฟล์หนึ่งคือ ~7 MB ของโค้ดที่ V8 เก็บไว้จนกว่าจะเก็บกวาด — isolate ต่อไฟล์
ทิ้งมันทั้งก้อน ส่วน realm ที่ใช้ซ้ำต้องอยู่กับมันจนเพดานถูกชนแล้วเก็บกวาดตลอดเวลา. ที่แถวแรก
ประหยัดได้จริง ~90 ms/ไฟล์ (jsdom cold import 540 ms แต่ code cache ทำให้เหลือ ~70-100 ms
ต่อไฟล์เมื่อ compile ถูกแคชแล้ว) ⇒ ทั้งคอร์ปัส ~7 s จาก 300 s แลกกับ RSS 3.6 เท่าและ timeout
⇒ **ไม่เปิดใช้**: คง isolate ต่อไฟล์ (isolation ฟรี, RSS 475 MB) และบันทึกตัวเลขนี้ไว้
ถ้าจะกลับมาทำ ต้องแยก context ต่อไฟล์ซึ่ง V8 ทำไม่ได้กับ module table เดียวกัน.
