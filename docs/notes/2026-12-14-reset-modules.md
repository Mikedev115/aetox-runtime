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
