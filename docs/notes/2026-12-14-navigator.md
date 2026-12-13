# navigator: global ของ Node ≥ 21 ในไฟล์ `@vitest-environment node`

ไฟล์ที่รันด้วย `@vitest-environment node` เห็น `navigator` เป็น object จริงแล้ว — spread ได้, ฟิลด์
ครบเท่าที่ Node 22.22.1 มี (`userAgent`, `platform`, `language`, `languages`,
`hardwareConcurrency`), ค่ามาจากเครื่องที่รัน ไม่ใช่ค่าคงที่ — และไฟล์ที่มีหน้าเว็บยังได้
`navigator` ของ window ตามเดิม `src/test/audioDevices.test.ts` (spread `{...navigator,
mediaDevices}`) เขียวทั้งไฟล์; corpus differing 38 → **37**, ไม่มีไฟล์เขียว→แดง

## 0. Node ประกาศ `navigator` ที่ไหน — จาก `.aetox-rt/refs/node`

| path:line | อ่านว่า |
|---|---|
| `lib/internal/process/pre_execution.js:453-462` | `setupNavigator()`: `exposeLazyInterfaces(globalThis, 'internal/navigator', ['Navigator'])` (:460) แล้ว `defineReplaceableLazyAttribute(globalThis, 'internal/navigator', ['navigator'], false)` (:461) — `false` คือ **ไม่มี setter**; ปิดทั้งคู่ได้ด้วย `--no-experimental-global-navigator` (:455) |
| `lib/internal/util.js:700-741` | descriptor ที่ได้จากฟังก์ชันนั้น: `{ enumerable: true, configurable: true, get, set: writable ? set : undefined }` |
| `lib/internal/navigator.js:81-158` | `class Navigator` + getters บน prototype: `hardwareConcurrency` (:100-103), `locks` (:108-111), `language` (:116-124), `languages` (:129-132), `userAgent` (:137-140), `platform` (:145-147); `ObjectDefineProperties(... kEnumerableProperty)` (:151-158) ทำให้ทั้งห้า enumerable |
| `lib/internal/navigator.js:24, 90-95, 163` | `kInitialize` เป็นทางเดียวที่เข้า constructor ได้; `new Navigator()` อื่น ๆ = `ERR_ILLEGAL_CONSTRUCTOR`; singleton ถูกสร้างที่นี่ |
| `lib/internal/navigator.js:41-79` | `getNavigatorPlatform(arch, platform)` — `'Win32'`, `'MacIntel'`, `'Linux x86_64'` … |
| `doc/api/globals.md:743-752, 754-767, 769-788, 790-808, 859-887` | ฟิลด์และความหมาย; `navigator.locks` added **v24.5.0** (:810-814) |
| `rust/src/native.rs:294` | runtime ตอบเป็น Node **22.22.1** ⇒ `Node.js/22` และยังไม่มี `locks` |

## 1. ฟิลด์และแหล่งค่า

| ฟิลด์ | Node อ่านจาก | ที่นี่อ่านจาก | ค่าที่วัดได้เครื่องนี้ |
|---|---|---|---|
| `userAgent` | `'Node.js/'` + major ของ `process.version` (`navigator.js:137-140`) | `versions.node` จาก `cb_versions` (`native.rs:304-315`) | `Node.js/22` |
| `platform` | `getNavigatorPlatform(arch, platform)` (`:145-147`) | `N.osInfo().arch` (`osinfo.rs:13`) + `process.platform` (`prelude` `jobPlatform`) | `Win32` |
| `hardwareConcurrency` | `getAvailableParallelism()` (`:100-103`) | `N.osInfo().cpus` — ค่าเดียวกับ `os.availableParallelism()` (`node/os.js:69-71`) | `16` |
| `language` | `getDefaultLocale() \|\| 'en-US'` (`:116-124`) — อ่านทุกครั้ง ไม่ cache | `Intl.DateTimeFormat().resolvedOptions().locale` (ICU ตัวเดียวกับที่ binding อ่าน) fallback `'en-US'` | `th-TH` |
| `languages` | frozen `[language]` (`:129-132`) | เหมือนกัน (`Object.freeze`) | `["th-TH"]` |
| `locks` | v24.5.0 | **ไม่มี** — ตั้งใจ เพราะ runtime ตอบเป็น 22 (fixture ยืนยันว่าขาด) | — |

เทียบกับ Node 22.23.2 บนเครื่องเดียวกัน (`node -e`): `Node.js/22`, `Win32`, `th-TH`,
`["th-TH"]`, `16` — ตรงกันทุกค่า

## 2. ที่แก้

| ไฟล์ | อะไร |
|---|---|
| `rust/src/js/prelude.js:1358-1514` | บล็อก `navigator` ทั้งหมด: `navFacts()` (`N.osInfo` ครั้งเดียว), `navigatorPlatform()` (mapping ของ Node), `navigatorLanguage()` (ICU ผ่าน `Intl`), `Navigator` ที่รับเฉพาะ `NAV_INIT`, getters ห้าตัว enumerable+configurable บน prototype, `G.Navigator` (non-enumerable, writable, configurable) และ `G.navigator` (enumerable, configurable, **getter เดียว ไม่มี setter** ตาม Node) |
| `rust/src/js/vitest.js:1413-1427` | `unstub()` คืน **descriptor** เดิม (`Reflect.deleteProperty` เมื่อไม่มีของเดิม) แทนการ assign ค่า |
| `rust/src/js/vitest.js:1496-1510` | `stubGlobal` เก็บ `Object.getOwnPropertyDescriptor` แล้วติดตั้งด้วย `defineProperty({value,writable,configurable,enumerable})`; `unstubGlobals`/`unstubAllGlobals` คืน `vi` เหมือน vitest |
| `fixtures/vitest-api/navigator-node.test.ts` | 5 เทสต์: รูปร่าง+spread, ค่าที่มาจากเครื่อง, descriptor, `Navigator` ที่สร้างไม่ได้, stub→unstub |
| `fixtures/vitest-api/navigator-dom.test.ts` | 2 เทสต์: `navigator` เป็นของ window (`userAgent` มี `jsdom`, ไม่ใช่ `Node.js/`), unstub คืนของ window |

## 3. `stubGlobal` ต้องเป็น descriptor ไม่ใช่ค่า

`navigator` ของ Node เป็น accessor ที่ไม่มี setter ⇒ ใน strict module (ทุกไฟล์เทสต์) `globalThis
.navigator = x` โยน `TypeError: Cannot set property navigator of #<Object> which has only a
getter` (วัดบน node 22.23.2 แล้ว) ของเดิมใน `vitest.js` เป็น assignment ตรง ๆ จึงจะพังทั้ง
`stubGlobal` และ `unstubAllGlobals` เมื่อ descriptor ใหม่เข้าที่

vitest 4.1.12 ทำแบบ descriptor (`node_modules/vitest/dist/chunks/test.DNmyFkvJ.js`):
`:3619-3624` เก็บ descriptor เดิมแล้ว `Object.defineProperty(globalThis, name, {value, writable:
true, configurable: true, enumerable: true})`, `:3637-3643` คืน descriptor เดิมหรือ
`Reflect.deleteProperty` เมื่อไม่มีของเดิม แล้ว `return utils` ทั้งคู่ — ที่นี่ทำตามเป๊ะ

ผลข้างเคียงที่ตั้งใจ: global ที่เดิม "ไม่มี" ยังคืนค่าเป็น delete เหมือนเดิม และ global ที่เป็น
accessor (ของ DOM) คืน getter/setter ตัวเดิมกลับมา ไม่ใช่ค่าที่อ่านได้ตอนนั้น

## 4. ไม่ทับ `navigator` ของ window

| ที่ | ทำไมไม่พัง |
|---|---|
| `internal/tests/dom.mjs:50-64` | ติดตั้งทุกชื่อของ window ด้วย `Object.defineProperty` + `configurable: true` ⇒ descriptor ของ host ถูกทับได้เพราะ configurable (และไม่ใช่ชื่อใน `KEEP` `:111-124`) |
| `internal/tests/jsdom-window.mjs:80, 93, 115` | `'Navigator'` และ `'navigator'` อยู่ใน `PAGE` ⇒ เงื่อนไข `name in globalThis && !PAGE.has(name)` (:115) ไม่กรองทิ้ง แม้ host จะมีชื่อนี้แล้ว — ก่อนรอบนี้ host ไม่มี จึงไม่เคยถูกถาม |
| `fixtures/vitest-api/navigator-dom.test.ts` | พิสูจน์สามข้อ: `navigator === window.navigator`, `userAgent` มี `jsdom` และไม่ขึ้นต้น `Node.js/`, `navigator instanceof window.Navigator` |

## 5. ผลวัด (รันจริง)

คำสั่ง (cwd `D:\Aetox\aetox-runtime` นอกจากที่ระบุ):

```
pwsh -File verify/build-windows.ps1
# cwd D:\Aetox\Aetox\desktop\frontend
bin\aetox-rt-tools.exe test --workers=1 --dom=auto <2 fixtures + src\test\audioDevices.test.ts>
D:\Aetox\aetox-runtime\bin\aetox-rt-tools.exe test --json --workers=8 --dom=auto --include=*.test.ts src\test
node bench\parity.mjs --ours=.aetox-rt\tmp\parity-navigator2.ndjson --vitest=.aetox-rt\tmp\parity-vitest.json
pwsh -File verify/windows.ps1
```

| # | สิ่งที่วัด | ผล |
|---|---|---|
| 1 | `cargo build` ผ่าน `verify/build-windows.ps1` | ผ่าน; snapshot `2,453,608` bytes (เดิม 2,439,080 = +14,528) |
| 1 | fixtures `--workers=1 --dom=auto` | 2/2 ไฟล์ผ่าน (node 5 เทสต์ + jsdom 2 เทสต์); ไฟล์ที่จงใจทำให้พังล้มจริงพร้อมชื่อเทสต์ (ตรวจว่า assert รัน) |
| 2 | `src\test\audioDevices.test.ts` | **ผ่านทั้งไฟล์** (เดิมแดงที่ `...navigator`) |
| 3 | `go test ./internal/...` | ok ทุกแพ็กเกจ (bundle 1.454s, rtd 1.315s, ที่เหลือ cached) |
| 3 | `verify/windows.ps1` | **16 PASS · WINDOWS GATE GREEN** (F26 ratio 0.39/1.25/0.28/1.28, F27/F28 identical) |
| 4 | corpus 592 ไฟล์ `--workers=8 --dom=auto` | passed **513**, failed 79, timeouts 0, killed 0, wall **571.6 s** (รอบแรก 512/80, 565.1 s) |
| 4 | `bench/parity.mjs` | **differing 37** (เดิม 38) · same 513 · both-red 42 · green→red **0** · red→green 1 (`audioDevices`) |

รอบแรกของ corpus มี 1 ไฟล์ล้มด้วย `dom: installer.install is not a function`
(`runResult.test.ts`) — อาการเดิมของ DOM install ที่เคยเกิดกับ `teamMadePane` ใน
`parity-host.ndjson` วันที่ 13 ธ.ค. ไม่ใช่ผลของรอบนี้: รอบสองไฟล์นั้นเขียว และ diff รายไฟล์ของ
สองรอบต่างกันแค่ไฟล์นั้นไฟล์เดียว

## 6. ที่เหลือ / ข้อจำกัด

- `navigator.locks` ไม่มี จนกว่า `NODE_VERSION` (`native.rs:294`) จะข้าม 24 — fixture
  assert ว่าขาดอยู่ จะได้ล้มเตือนตอนอัปเวอร์ชัน
- `language` พึ่ง ICU ของ V8 (`Intl`) — build ที่ไม่มี ICU จะได้ `en-US` ซึ่งเป็น fallback ของ
  Node เองเช่นกัน
- spread `{...navigator}` ได้ `{}` ทั้งบน Node จริงและที่นี่ (getters อยู่บน prototype) —
  fixture เขียนไว้ให้ตรงตามนั้น ไม่ใช่ให้ดูสวย
