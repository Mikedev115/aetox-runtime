# อ่าน Bun กับ Node จาก source: semantics ที่ `aetox-rt test` ต้องเทียบกับ vitest 4.1.12

2026-12-14 · `D:\Aetox\aetox-runtime` branch `shim-gaps` · งานนี้อ่าน clone สองตัวใน
`.aetox-rt/refs/` (ไม่เข้า git — `.gitignore:24` มี `.aetox-rt/` อยู่แล้ว) และวัดด้วยไบนารีที่เครื่องมี

clone ที่ใช้ (อ่านจาก `git log -1` ในแต่ละ clone):

| clone | path | HEAD | วันที่คอมมิต |
|---|---|---|---|
| Bun | `.aetox-rt/refs/bun` | `ab8007bad4ec0105906df01cfcd67a828e79fb38` | 2026-12-13 01:44 −0800 |
| Node | `.aetox-rt/refs/node` | `f8decb92621dc89a4ec6038c69c103ca551f1df4` | 2026-12-13 13:29 +0000 |

ทั้งคู่ `--depth=1 --filter=blob:none` · ทุก `path:line` ใน note นี้เปิดจากสอง clone นี้จริง
(สคริปต์ตรวจท้าย note) · ส่วนที่วัดด้วยไบนารียืนยันแยกไว้ใน §7 พร้อมเลขเวอร์ชัน

**ทำไมสองตัวนี้:** Bun คือ harness ที่ย้ายจาก Zig ไป Rust แล้ว (`src/bun.js/test/*.zig` ไม่มีอยู่ใน
HEAD นี้แล้ว — ทั้งตัว runner อยู่ที่ `src/runtime/test_runner/` เป็น `.rs` + `.bind.ts`) และ Node คือ
harness เดียวกันที่เขียนด้วย JS ล้วน เราไม่ได้ลอกจากตัวใดตัวหนึ่ง แต่ใช้ทั้งคู่เป็นตัวอย่างว่า
semantics ไหน "อยู่ที่ตัวเรียกใช้โค้ดของเทสต์" และ semantics ไหน "อยู่ที่ event loop / module loader"
ซึ่งเป็นเส้นแบ่งเดียวกับที่เราต้องเลือกว่าจะเขียนส่วนนั้นที่ Rust/Go หรือที่ JS realm

## 1. `describe`/`it` modifiers และคำถามว่า describe ที่ถูก skip เรียก body ไหม

### Bun — เรียก

| path:line | อ่านว่า |
|---|---|
| `src/runtime/test_runner/ScopeFunctions.rs:90-94` | `.skip`/`.todo` เป็น getter คืน chainable ตัวใหม่ที่ติด `SelfMode::Skip`/`Todo` |
| `src/runtime/test_runner/ScopeFunctions.rs:117-118` | `.only` = `self_only: true` |
| `src/runtime/test_runner/ScopeFunctions.rs:120-130` | `.if`/`.runIf`/`.skipIf`/`.todoIf` — `generic_if` ตัดสิน condition แล้วคืน chainable ที่ skip หรือไม่ skip |
| `src/runtime/test_runner/ScopeFunctions.rs:141-146` | `.each(table)` และ `.for(table)` — เก็บตารางไว้ใน object เดียวกันแล้วรอ call ถัดไป |
| `src/runtime/test_runner/ScopeFunctions.rs:337-342` | `Skip`/`Todo` ⇒ `CallbackMode::Allow` คือ callback **เป็น optional ไม่ใช่ถูกทิ้ง** |
| `src/runtime/test_runner/ScopeFunctions.rs:577-586` | describe ทุกตัวถูก `append_describe` แล้ว `Collection::enqueue_describe_callback` โดยไม่มีเงื่อนไข mode |
| `src/runtime/test_runner/Collection.rs:39-61` | enqueue ไม่ดู mode — เก็บ callback ลง queue ตรง ๆ |
| `src/runtime/test_runner/Collection.rs:85-96` | ตอน pop ออกมารัน กรองด้วยเรื่องเดียวคือ scope นั้น `failed` ไหม |
| `src/runtime/test_runner/Collection.rs:98-137` | `step()` เรียก callback ของ describe ทุกตัวที่เข้าคิว |
| `src/runtime/test_runner/bun_test.rs:2067-2072` | callback ของ **test entry** ถูกทิ้งเมื่อ `ScopeMode::Skip` (เก็บไว้ให้ `Todo` เฉพาะเมื่อสั่ง `--todo`) |
| `src/runtime/test_runner/Execution.rs:1265-1276` | `Skip` ⇒ `Result::Skip`, `Todo` ⇒ `Result::Todo`, `FilteredOut` ⇒ `SkippedBecauseLabel` |

⇒ `describe.skip` **เรียก body** (ช่วง collection) ลูกข้างในจึงถูกลงทะเบียนและถูกรายงานเป็น skip
ส่วน `it.skip` **ไม่เรียก body** เพราะ callback ถูกตัดทิ้งตั้งแต่สร้าง entry

### Node — ไม่เรียก

| path:line | อ่านว่า |
|---|---|
| `lib/internal/test_runner/harness.js:386-396` | `skip`/`todo`/`only`/`expectFailure` เป็น option ตัวเดียวกันของ `test`/`suite` factory |
| `lib/internal/test_runner/test.js:761-763` | constructor ของ `Test`: `if (skip) { fn = noop; }` — เกิดก่อนทุกอย่าง |
| `lib/internal/test_runner/test.js:1858-1859` | `Suite`: `buildSuite = this.createBuild()` แล้ว `this.fn = noop` |
| `lib/internal/test_runner/test.js:1881` | `createBuild` จับ `this.fn` — ซึ่งเป็น `noop` ไปแล้วถ้า `super(options)` เห็น `skip` |
| `lib/internal/test_runner/test.js:1932-1956` | `run()` await `buildSuite`; ถ้า `this.skipped` ให้ `subtests = []` คือไม่ start ลูกเลย |
| `lib/internal/test_runner/test.js:1236-1239` | test ที่ถูก skip ถือว่า pass |
| `lib/internal/test_runner/test.js:1413` | `beforeEach` ไม่รันให้ test ที่ถูก skip |
| `lib/internal/test_runner/harness.js:422-431` | พื้นผิวทั้งหมดที่ `node:test` ส่งออก: `test`, `suite`, `before`, `after`, `beforeEach`, `afterEach` |

⇒ `describe.skip` **ไม่เรียก body** ลูกข้างในจึงไม่มีอยู่จริงตั้งแต่แรก (วัดได้ใน §7: Node รายงาน
`ok 1 - skipped suite # SKIP` เป็นบรรทัดเดียว ไม่มีลูก)

### ตาม vitest ต่างจาก Bun/Node ตรงไหน

| | describe.skip เรียก body | it.skip เรียก body |
|---|---|---|
| vitest 4.1.12 (`@vitest/runner/dist/chunk-artifact.js:1884-1897` `collect()` เรียก `factory(test)` ไม่มีเงื่อนไข mode; `:2462-2473` เรียก `collect()` ของทุก collector; `:3122-3127` skip/todo ตั้งผลแล้วหยุดก่อนลูก) | **เรียก** | ไม่เรียก |
| Bun (ตารางบน) | **เรียก** — เหมือน vitest | ไม่เรียก |
| Node (ตารางบน) | **ไม่เรียก** — ต่างจาก vitest | ไม่เรียก |

⇒ ฝั่งนี้ vitest อยู่ข้าง Bun · shim ของเราทำถูกแล้ว: `rust/src/js/vitest.js:333-336` เรียก body
"while collecting whatever the mode is" และ `:1275-1290` ลงทะเบียน test ที่ skip/todo พร้อมชื่อ
แต่ไม่เรียกมัน — งานที่เหลือคือ **นับและรายงานให้ครบ** ไม่ใช่แก้ collection

## 2. `test.each` / `describe.each`: ชื่อ และการ spread แถว

| path:line | อ่านว่า |
|---|---|
| `@vitest/runner/dist/chunk-artifact.js:1953-1983` | `suiteFn.each` — `arrayOnlyCases = cases.every(Array.isArray)`; ถ้าทุกแถวเป็น array เรียก `handler(...items)` ไม่งั้น `handler(i)` ทั้งก้อน · `suiteFn.for` (`:1984-1995`) ต่างกันตรงที่ส่ง item เดียวเสมอ |
| `@vitest/runner/dist/chunk-artifact.js:2166-2168` | `formatName` — string ใช้ตามนั้น, function ใช้ `.name` หรือ `<anonymous>` |
| `@vitest/runner/dist/chunk-artifact.js:2169-2187` | `formatTitle` — pre-pass `%#` (index) / `%$` (index+1) โดย escape `%%` ก่อน แล้วค่อยคืน; `%f` ยกเครื่องหมายของ `-0`/`-NaN` ตามลำดับ placeholder |
| `@vitest/runner/dist/chunk-artifact.js:2190-2198` | `$prop` — `$` ตามด้วย `[$\w.]+`; ถ้า item แรกไม่ใช่ object และ key ไม่ใช่ตัวเลขล้วน ปล่อยไว้ตามเดิม; value ผ่าน `objDisplay` (truncate ตาม chaiConfig) |
| `src/runtime/test_runner/ScopeFunctions.rs:377-384` | Bun: `spread_rows` เป็นจริงเมื่อ `Rows::Each` และ (jest flavor) หรือ (vitest flavor และ **ทุก** แถวเป็น array) |
| `src/runtime/test_runner/ScopeFunctions.rs:401-410` | แถวที่เป็น array ถูกกางเป็น `args_list`; แถวอื่นส่งทั้งก้อนเป็น arg เดียว |
| `src/runtime/test_runner/ScopeFunctions.rs:412-422` | สร้างชื่อด้วย `format_vitest_title` (vitest flavor) หรือ `format_label` (jest flavor) |
| `src/runtime/test_runner/jest.rs:752-776` | `write_placeholder` — `%s` (string/function/error/object ที่ไม่มี builtin `toString`), `%j` (JSON, `[Circular]`), `%c` (ว่าง), `%d`/`%i`/`%f` (numeric, BigInt → inspect, symbol → NaN), อื่น ๆ → inspect |
| `src/runtime/test_runner/jest.rs:811-858` | `format_label` (jest flavor) — `%%`, `%#`, `%$`, `%s|%d|%i|%f|%j|%o|%O|%p|%c`, `$prop` พร้อม path `a.b` |
| `src/runtime/test_runner/jest.rs:1021-1078` | `format_vitest_title` — `%#`/`%$` pre-pass, `%f` ของ `-0`, ตัว placeholder ที่ไม่มี arg เหลือถูกปล่อยไว้ทั้งคู่ (`%` + ตัวอักษร) |
| `src/runtime/test_runner/jest.rs:963-1003` | `write_vitest_attributes` — `$key` รับ array index ด้วย (`items["01"]` ไม่นับ), string ถูก truncate, ที่เหลือ inspect |
| `lib/internal/test_runner/harness.js:422-431` | Node: ไม่มี `.each` เลยในพื้นผิวที่ส่งออก |

**Node ไม่มี `each` และไม่มี printf title** — ทั้ง `lib/test.js` และ `lib/internal/test_runner/*.js`
ไม่มี `.each` (ค้นทั้งสองไฟล์แล้ว) ชื่อ test ของ Node มาจาก string ที่ผู้เขียนส่งตรง ๆ
⇒ เรื่องนี้ **Bun เป็นแหล่งอ้างอิงเดียว** ในสองตัวที่ clone มา

### ตาม vitest ต่างจาก Bun/Node ตรงไหน

| | บน array row | บน object row | placeholder |
|---|---|---|---|
| vitest | spread **ถ้าทุกแถวเป็น array** (`@vitest/runner/dist/chunk-artifact.js:1962-1978`) | ส่งทั้ง object เป็น arg เดียว | `%s %d %i %f %j %o %# %$ %%` + `$prop` (`:2169-2198`) |
| Bun | กติกาเดียวกัน (`src/runtime/test_runner/ScopeFunctions.rs:377-384`) | เหมือนกัน | ชุดเดียวกัน + `%O %p %c` เพิ่ม (`src/runtime/test_runner/jest.rs:828`) — มากกว่า vitest |
| Node | ไม่มี `.each` | ไม่มี | ไม่มี |

⇒ เราไม่ต้องทำอะไรเพิ่มถ้า shim ทำตาม `@vitest/runner/dist/chunk-artifact.js:1953-1995, 2169-2210` อยู่แล้ว ซึ่ง
`rust/src/js/vitest.js:366-385` (`makeEach`) ทำ · สิ่งที่ต้องระวังคือ **`%O`/`%p` ของ Bun ไม่มีใน vitest**
— คัดลอกมาจาก Bun ทั้งดุ้นไม่ได้

## 3. Fake timers: รองรับอะไร และ fake ที่ชั้นไหน

### Bun — fake ที่ชั้น event loop

| path:line | อ่านว่า |
|---|---|
| `src/runtime/test_runner/timers/FakeTimers.rs:58-75` | `Api` มี setTimeout, clearTimeout, setInterval, clearInterval, setImmediate, clearImmediate, nextTick, queueMicrotask, requestAnimationFrame, cancelAnimationFrame, Date, Performance, hrtime, PerformanceObject |
| `src/runtime/test_runner/timers/FakeTimers.rs:95-113` | ชื่อที่รับใน `toFake`/`toNotFake`: 14 ตัวข้างบน + `requestIdleCallback`, `cancelIdleCallback`, `Intl`, `Temporal` ที่รับชื่อแต่ไม่มีอะไรให้ fake |
| `src/runtime/test_runner/timers/FakeTimers.rs:152-164` | `ApiSet::DEFAULT` = setTimeout/clearTimeout/setInterval/clearInterval/rAF/cancelAF/Date/Performance/hrtime; `IMMEDIATES` (setImmediate/clearImmediate) เพิ่มให้เฉพาะ vitest flavor — คือ **vitest flavor fake setImmediate ด้วย, bun:test ไม่ fake** |
| `src/runtime/test_runner/timers/FakeTimers.rs:596-620` | `set_timeout_clock()` คืน `Clock::Fake` — ตัวที่ถูกสลับคือ **นาฬิกาของ timer ใน event loop** ส่วนฟังก์ชัน JS ยังเป็น object เดิม |
| `src/runtime/test_runner/timers/FakeTimers.rs:786-830` | `uninstall`/`install` — ติดตั้ง/ถอดชุด fake ทั้งชุดพร้อมกัน (ไม่ใช่ทีละฟังก์ชัน) |
| `src/runtime/test_runner/timers/FakeTimers.rs:1048-1087` | `run_all` / `run_all_immediates` แยกกัน — `runAllTimers` ไม่รัน `setImmediate` |
| `src/runtime/test_runner/timers/FakeTimers.rs:1466` | จุดเริ่มของนาฬิกา: `setSystemTime()` ถ้าไม่มีก็ `Date.now()` |
| `src/runtime/test_runner/timers/FakeTimers.rs:1567-1578` | `advance_timers_by_time` / `advance_timers_to_next_timer` — API ที่ vitest เรียก |

### Node — fake ที่ชั้น JS

| path:line | อ่านว่า |
|---|---|
| `lib/internal/test_runner/mock/mock_timers.js:76-83` | `SUPPORTED_APIS`: `setTimeout`, `setInterval`, `setImmediate`, `Date`, `scheduler.wait`, `AbortSignal.timeout` — **ไม่มี performance, ไม่มี nextTick/queueMicrotask** |
| `lib/internal/test_runner/mock/mock_timers.js:58` | `kInitialEpoch = 0` — นาฬิกาเริ่มที่ 0 ไม่ใช่เวลาจริง |
| `lib/internal/test_runner/mock/mock_timers.js:157-163` | ของ fake คือ `FunctionPrototypeBind(this.#createTimer, …)` — ฟังก์ชัน JS ที่เขียนใหม่ ไม่ใช่ native |
| `lib/internal/test_runner/mock/mock_timers.js:640-688` | ตาราง `toFake`/`toReal` เขียนทับ `globalThis` และ `AbortSignal.timeout` ทีละตัว; `Date` ถูกแทนทั้ง constructor |
| `lib/internal/test_runner/mock/mock_timers.js:702-713` | `tick(ms)` — เพิ่ม `#now` แล้วรันคิวที่ `runAt <= now` |
| `lib/internal/test_runner/mock/mock_timers.js:780-822` | `setTime`, `reset`, `runAll` |

### ตาม vitest ต่างจาก Bun/Node ตรงไหน

| | ที่ fake | อะไรถูก fake โดย default | นาฬิกาเริ่มที่ |
|---|---|---|---|
| vitest 4.1.12 (`docs/notes/2026-12-12-vitest-api-read-from-source.md` §5 อ้าง `vitest/dist/chunks/test.DNmyFkvJ.js:3292-3301`) | JS — `@sinonjs/fake-timers` เขียนทับ global function | ทุก timer ที่ sinon รู้จัก **ยกเว้น `nextTick` และ `queueMicrotask` ที่คงเป็นของจริง** | เวลาจริง (`Date.now()`) |
| Bun | event loop (`src/runtime/test_runner/timers/FakeTimers.rs:596-620`) | setTimeout/clear/setInterval/clear/rAF/cancelAF/Date/`performance.now`/hrtime + setImmediate เฉพาะ vitest flavor | เวลาจริง (`:1466`) |
| Node | JS (`lib/internal/test_runner/mock/mock_timers.js:157-163`) | ตาม `apis` ที่ขอ — default คือทั้ง 4 ตัวหลัก + Date | 0 (`:58`) |

⇒ สองเรื่องที่ต่างจาก vitest และมีผลกับ verdict จริง: **Bun fake `performance` และ `hrtime` แต่ vitest
ไม่**, และ **Bun fake ที่ชั้น event loop ไม่ใช่ที่ตัวฟังก์ชัน** — ของเราที่ `rust/src/js/vitest.js:982-1004`
ยังสลับแค่ `setTimeout`/`clearTimeout`/`Date.now` ซึ่งไม่ตรงทั้ง vitest และทั้งสองตัวนี้ (§9)

## 4. mock / automock: `vi.mock(spec)` ที่ไม่มี factory คืนอะไร

### Bun — `vi.mock(spec)` ไม่มี factory **โยน error**

| path:line | อ่านว่า |
|---|---|
| `src/runtime/test_runner/jest.rs:429-437` | `mock.module`, `jest.mock` ถูกผูกกับ host function ตัวเดียวกันคือ `JSMock__jsModuleMock` |
| `src/runtime/test_runner/jest.rs:451-463` | `vi.mock` ก็ตัวเดียวกัน (`:452`); `vi.fn`/`vi.spyOn`/`vi.restoreAllMocks`/`clearAllMocks`/`resetAllMocks` เป็นตัวอื่น |
| `src/jsc/bindings/BunPlugin.cpp:6488-6501` | ถ้า argument ที่สองไม่ callable: ถ้าเป็น entry `MockModule` ⇒ **โยน** `"mock(module, fn) requires a function"`; entry อื่น (`ViDoMock`/`JestDoMock`, `:7519-7527`) ยอมรับ `undefined` หรือ object และอ่าน `{ spy: true }` ได้ |
| `src/jsc/bindings/BunPlugin.cpp:517-521` + `:534` | ค่า factory คือ "A function, a string (the path of a `__mocks__` file), or empty (automock the original's exports)" |
| `src/jsc/bindings/BunPlugin.cpp:6517-6521` | ไม่มี factory ⇒ หา manual mock ใน `__mocks__` ก่อน |
| `src/jsc/bindings/BunPlugin.cpp:6546-6549` | ไม่มี factory หรือ factory เป็น string ⇒ `importsOriginal = true` (automock อ่านของจริง) |
| `src/jsc/bindings/BunPlugin.cpp:2055` | `automockExports` — ที่สร้าง mock แทน export ของโมดูลจริง |

⇒ เส้นทาง automock มีอยู่จริง แต่ **ไม่ผ่าน `vi.mock(spec)`** — ผ่าน `doMock` (ที่ HEAD) ซึ่งเป็น host
function คนละตัว · บนไบนารี 1.4.5 ที่เครื่องมี `vi.doMock` ยังไม่มี (§7) ⇒ สำหรับเราที่ใช้ `vi.mock`
ความหมายคือ: **ไม่มี factory = error ไม่ใช่ automock**

### spy API

`src/jsc/bindings/JSMockFunction.cpp:1124-1145` — พื้นผิวทั้งหมดของ mock function หนึ่งตัว:
`mock`, `_protoImpl`, `getMockImplementation`, `getMockName`, `mockClear`, `mockReset`, `mockRestore`,
`mockImplementation`, `mockImplementationOnce`, `withImplementation`, `mockName`, `mockReturnThis`,
`mockReturnValue`, `mockReturnValueOnce`, `mockResolvedValue`, `mockResolvedValueOnce`,
`mockRejectedValue`, `mockRejectedValueOnce`, `mockThrow`, `mockThrowOnce`

### Node — ไม่มี factory ตั้งแต่แรก

| path:line | อ่านว่า |
|---|---|
| `lib/internal/test_runner/mock/mock.js:700-773` | `mock.module(specifier, options)` — options คือ `{ cache, exports, namedExports, defaultExport }`; **ไม่รับ factory** และคืน `MockModuleContext` (`:772`) |
| `lib/internal/test_runner/mock/mock.js:486` | `MockTracker` — `fn`, `method`, `getter`, `setter`, `module`, `property`, `reset`, `restoreAll` |
| `lib/internal/test_runner/mock/mock.js:95-215` | `MockFunctionContext` — `callCount`, `mockImplementation(Once)`, `mockReturnValue`, `mockResolvedValue`, `mockRejectedValue`, `mockThrownValue`, `restore`, `resetCalls`, `nextImpl` |

### ตาม vitest ต่างจาก Bun/Node ตรงไหน

| | `vi.mock(spec)` ไม่มี factory |
|---|---|
| vitest (`@vitest/mocker/dist/chunk-mocker.js:259-264` ส่ง factory ที่ห่อ `importActual`; `:407`, `:435` ไม่มี factory ⇒ `AutomockedModule`) | **automock**: โหลดของจริงแล้วสร้าง export ปลอมจาก AST (`@vitest/mocker/dist/chunk-automock.js:381` `automockModule`) · คืน `undefined` |
| Bun (ตารางบน) | **โยน error** |
| Node (`lib/internal/test_runner/mock/mock.js:700-773`) | ไม่มีรูปนี้ — ต้องเขียน exports เอง |

⇒ ตรงนี้ vitest และ Node ต่างกันคนละทาง และ **Bun ไม่ใช่ตัวแทน vitest** — ถ้า project เรียก
`vi.mock('../x')` ล้วน ๆ แล้ว Bun ไม่ผ่าน แต่ vitest ผ่าน · shim เราตอนนี้เก็บ factory ลง `Map`
(`rust/src/js/vitest.js:1073-1125`) ⇒ กรณีไม่มี factory คือ automock ที่เรายังไม่มี ไม่ใช่ error

## 5. Module isolation และ `vi.resetModules`

### Bun — ทุกไฟล์ใน process เดียว, global เดียว, module registry เดียว โดย default

| path:line | อ่านว่า |
|---|---|
| `src/runtime/cli/Arguments.rs:990-993` | คำอธิบาย flag: `--isolate` — "Run each test file in a fresh global object … \"modules\": keep the global object and load each file's modules afresh"; `--no-isolate` — "let each worker keep one global and module registry across the files it runs … files can see each other's leftovers" |
| `src/runtime/cli/Arguments.rs:2462-2467` | `isolate = isolate.is_some() && !no_isolate` ⇒ **ไม่ใส่ flag = false** (ไม่มี isolation) |
| `src/runtime/cli/test_command.rs:3751` | ระหว่างเปลี่ยนไฟล์: `JSMock__undoModuleMocksOfTestFile(global, next_load_shares_global)` — mock ของไฟล์นั้นถูกถอน |
| `src/runtime/cli/test_command.rs:3758-3775` | รอโมดูลที่กำลังโหลดให้จบ แล้ว evict โมดูลที่ค้าง และ evict ตัวไฟล์เทสต์เอง ("it holds its own copies of the mock's importers") |
| `src/jsc/bindings/BunPlugin.cpp:7919-7947` | `resetModules(callFactoriesAgain)` — `vi.resetModules()` = ไม่เรียก factory ซ้ำและ **เก็บ package ที่อยู่ใน `node_modules` ไว้**; `jest.resetModules()` = เรียก factory ซ้ำและโหลด package ใหม่ |
| `src/jsc/bindings/BunPlugin.cpp:8051-8058` | ผูก `vi.resetModules` ⇒ `resetModules(..., false)`, `jest.resetModules` ⇒ `(..., true)` |
| `src/jsc/bindings/BunCompiledModules.h:130-131` | สัญญาของ `willResetModules`: "Every evaluated file of the program is loaded from disk again, as after a `delete` of its entry" |

⇒ `vi.resetModules()` ของ Bun **ไม่ทิ้ง export ที่ mock ไว้ และไม่โหลด package ซ้ำ** — ของ vitest
ที่เขาทำตามคือ evict เฉพาะไฟล์ของโปรแกรม

### Node — process ใหม่ต่อไฟล์

| path:line | อ่านว่า |
|---|---|
| `lib/internal/test_runner/runner.js:775` | `isolation = 'process'` เป็นค่า default |
| `lib/internal/test_runner/runner.js:553-585` | ต่อไฟล์: `spawn(process.execPath, args, …)` พร้อม `NODE_TEST_CONTEXT=child-v8` |
| `lib/internal/test_runner/runner.js:273` | โหมดไม่มี isolation ใช้ `--test-isolation=none` |
| `lib/internal/test_runner/runner.js:720` | `if (opts.isolation === 'none')` — ทางที่ไฟล์รันใน process เดียวกัน |
| `lib/internal/test_runner/runner.js:985-992` | `isolation === 'none'` ไม่รับ `options.env` |

⇒ module graph ของ Node **ใหม่ต่อ process** อยู่แล้วโดยธรรมชาติ ไม่มี API reset เพราะไม่มีอะไรต้อง
reset — เป็นคนละคำตอบกับคำถามของเรา ("ทำ cache ต่อไฟล์อย่างไร") คือ **ไม่ทำ cache ข้ามไฟล์เลย**

### ตาม vitest ต่างจาก Bun/Node ตรงไหน

| | ระหว่างไฟล์ | reset กลางไฟล์ |
|---|---|---|
| vitest (`vitest/dist/chunks/defaults.9aQKnqFk.js:47` `isolate: true`; `vitest/dist/chunks/test.DNmyFkvJ.js:3654-3657` `resetModules()` → `resetModules(state().evaluatedModules)`) | module registry ใหม่ต่อไฟล์ (`--no-isolate` ปิดได้) | `vi.resetModules()` ล้าง evaluated modules |
| Bun | global เดียว/registry เดียว, ถอน mock + evict ไฟล์เทสต์ (`src/runtime/cli/test_command.rs:3751-3775`) | `vi.resetModules` ตาม §5 บน |
| Node | process ใหม่ต่อไฟล์ (`lib/internal/test_runner/runner.js:775`) | ไม่มี |

⇒ vitest อยู่ตรงกลาง: ไม่ใช่ process ใหม่ (เหมือน Bun) แต่ registry ใหม่ต่อไฟล์ (เหมือน Node โดยผล)
· ของเราวันนี้ประเมิน module graph ครั้งเดียวต่อไฟล์แล้วรันซ้ำไม่ได้ — `rust/src/js/vitest.js:1157-1159`
`resetModules` โยนข้อความบอกให้รันไฟล์เดี่ยว ซึ่ง **ตรงกับ Node แต่ไม่ตรงกับ vitest/Bun**

## 6. สรุปว่า semantics ไหนควรอยู่ Rust/Go และไหนควรอยู่ใน JS realm

เกณฑ์: สิ่งที่ตัดสินว่า test หนึ่งตัว "ผ่าน/ตก/ถูกข้าม" ต้องอยู่ที่เดียวและเป็นที่ที่เราเชื่อถือได้
ส่วนสิ่งที่แตะ object ของ JS (builtin, prototype, function identity ที่ test เห็น) ต้องอยู่ใน JS realm

| semantics | อยู่ที่ไหนในสองตัวนี้ | ข้อสรุปของเรา |
|---|---|---|
| นับ/รายงาน skip·todo·only และการตัดสิน mode ก่อน-หลัง collection | Rust ทั้งหมด (`src/runtime/test_runner/Execution.rs:1265-1276`, `src/runtime/test_runner/bun_test.rs:2067-2072`) — Node ทำใน JS (`lib/internal/test_runner/test.js:1236`) | **Rust/Go**: เป็นการเดินต้นไม้ ไม่ใช่การรันโค้ด JS |
| การเรียก body ของ describe ตอน collection | Rust เรียกเอง (`src/runtime/test_runner/Collection.rs:98-137`) | **Rust/Go**: collection เป็นลูปของเรา ไม่ใช่ของ JS |
| printf title / `$prop` | Rust (`src/runtime/test_runner/jest.rs:811-1078`) — Node ไม่มี | **Rust/Go**: เป็น string ล้วน ไม่ต้องมี realm |
| fake timers | Rust ที่**นาฬิกา** (`src/runtime/test_runner/timers/FakeTimers.rs:596-620`) แต่ฟังก์ชันที่ test เห็นยังเป็น object เดียวกัน | **แยกสองชั้น**: นาฬิกา/คิวที่ Rust, ส่วน object ที่ test เห็นต้องสลับใน JS realm |
| spy/`vi.fn` call history | C++ class (`JSMockFunction.cpp`) ใน Bun, JS class ใน Node/Node mock.js | **JS realm** เป็นหลัก ที่ Rust เก็บเฉพาะ registry |
| module mock + `resetModules` | Rust/C++ ที่ตัว loader (`src/jsc/bindings/BunPlugin.cpp:7919-7947`) — Node ใช้ process | **ไม่ตัดสินใน note นี้**: ขึ้นกับว่า `aetox-rt` จะทำ module graph ที่ฝั่งไหนก่อน (§9) |

## 7. ที่วัดด้วยไบนารีจริง (ไม่ใช่การอ่าน)

ไบนารีที่มี: `node v22.23.2` บน PATH · `bun 1.4.5 (a7733435c)` ที่
`.tools\bun\bun-windows-x64\bun.exe` · **bun 1.4.5 เก่ากว่า clone HEAD `ab8007ba`** ⇒ ใช้ยืนยันเฉพาะ
ข้อที่ source กับผลวัดตรงกัน (§7.2) และใช้เป็น **ข้อขัดแย้งที่บันทึกไว้** ไม่ใช่ข้อสรุป (§7.3)

โปรแกรมวัดอยู่ที่ `.aetox-rt/tmp/` (ไม่เข้า git): `probe-skip-body.test.mjs`,
`probe-skip-body-bun.test.js`, `probe-bun-mock-forms.test.js`, `probe-bun-each2-timers2.test.js`,
`probe-bun-each-timers-mock.test.js`, `probe-node-timers.mjs`, `probe-mock-target.js`

### 7.1 describe.skip เรียก body ไหม — วัดได้

```
node --test probe-skip-body.test.mjs
  # PROBE normal test body called           ← ไม่มี "PROBE suite body called"
  ok 1 - skipped suite # SKIP              ← ไฟล์เดียว ไม่มีลูก
  ok 2 - skipped test # SKIP

bun test probe-skip-body-bun.test.js
  PROBE suite body called                  ← มี
  (skip) skipped suite > child of skipped suite
  (skip) skipped test
  PROBE normal test body called
```

⇒ ตรงกับ §1 ทั้งสองฝั่ง: Node ไม่เรียก body ของ suite ที่ skip, Bun เรียกและรายงานลูกเป็น skip

### 7.2 fake timers — ชั้นที่ถูกสลับ วัดได้

```
node --test probe-node-timers.mjs
  NODETIMERS {"stChanged":true,"siChanged":true,"seChanged":true,"dateChanged":true,
              "dateNow":0,"afterTick":{"immediate":1,"dateNow":1000}}
  NODETIMERS restored st=true date=true      ← คืน object เดิมหลัง reset()

bun test (ส่วน timers)
  TIMERS {"stChanged":false,"siChanged":false,"seChanged":false,"dnowChanged":false,
          "pnowChanged":true,"perfNow":0,"afterTick":{"dateNow":…+1000}}
```

⇒ Node เปลี่ยน **ตัวฟังก์ชัน** (identity เปลี่ยน, นาฬิกาเริ่ม 0) · Bun **ไม่เปลี่ยนตัวฟังก์ชัน**
แต่ `Date.now()` ขยับตามนาฬิกาและ `performance.now()` ถูกแทน — ตรงกับ §3 ที่บอกว่า Bun สลับนาฬิกา
ของ event loop ไม่ใช่ตัว global

### 7.3 ที่ไบนารีเก่ากว่า source — บันทึกไว้ ไม่ใช้ตัดสิน

`bun 1.4.5` ให้ `vi.mock(spec)` / `mock.module(spec)` ไม่มี factory **โยน** `TypeError: mock(module, fn)
requires a function` และ `vi.doMock`/`jest.doMock` **ไม่มี** — ตรงกับ §4 เฉพาะครึ่งแรก ครึ่งหลังต่างจาก
HEAD ที่มี `ViDoMock`/`JestDoMock` (`src/jsc/bindings/BunPlugin.cpp:7519-7527`)

`bun 1.4.5` ยังไม่จัด `%s` ใน `test.each` title (`P1 %s` ออกมาดิบ) แต่ `%d %i %f %j %o %# %% $prop`
จัดให้ — ซึ่งขัดกับ `src/runtime/test_runner/jest.rs:759-765` ของ clone ที่ handle `%s` ชัดเจน ⇒ **clone คือความจริงสำหรับเรา**
ไบนารี 1.4.5 คือของเก่า ไม่ใช่หลักฐานค้าน

## 8. สิ่งที่ note นี้เปลี่ยนในงานเรา

| ของเดิม | หลักฐาน | ต้องเปลี่ยนเป็น |
|---|---|---|
| `vi.mock(spec)` ไม่มี factory = เก็บลง Map เฉย ๆ | §4: vitest = automock, Bun = error | ตัดสินให้ชัดว่าเราจะ automock (ตาม vitest) หรือโยน — ตอนนี้เงียบทั้งสองทาง |
| fake timers สลับแค่ `setTimeout`/`clearTimeout`/`Date.now` | §3: vitest ไม่ fake nextTick/queueMicrotask แต่ fake ทุกตัวอย่างอื่น | เพิ่ม setInterval/setImmediate/performance ตาม vitest ไม่ใช่ตาม Bun |
| `resetModules` โยน error | §5: vitest ล้าง evaluated modules | ตัดสินว่า module graph ของเราจะ reset ได้ไหม (ผูกกับ §6 แถวสุดท้าย) |
| collection ของ describe | §1: ตรงกับ vitest แล้ว | ไม่ต้องแก้ — แค่รายงาน skipped/todo ให้ครบ |

## 9. สิ่งที่ยังเปิด

| ของที่ค้าง | หลักฐาน |
|---|---|
| `vi.resetModules` จะอยู่ Rust หรือ JS | ขึ้นกับว่า module graph ของ `aetox-rt test` จะถูกถือที่ฝั่งไหน — ยังไม่มีข้อสรุปใน note นี้ (§6) |
| automock ของ vitest (`@vitest/mocker/dist/chunk-automock.js:381`) ไม่ได้อ่านละเอียด | ต้องอ่าน `automockModule` ก่อนตัดสินว่าจะทำ — งานแยก |
| bun 1.4.5 เก่ากว่า clone | ถ้าต้องการยืนยันด้วยการรัน ต้อง build bun จาก clone (ยังไม่ได้ทำ) |
| `%O`/`%p`/`%c` ที่ Bun มีแต่ vitest ไม่มี | ไม่ต้องทำตาม แต่ต้องไม่บังเอิญคัดลอกมา |
| Node ไม่มี `.each` | ยืนยันแล้วว่าไม่มีใน `lib/internal/test_runner/harness.js:422-431` และค้นทั้ง `lib/test.js` — ไม่มีที่อื่น |

## 10. ไฟล์ที่งานนี้เขียน

note นี้ (`docs/notes/2026-12-14-parity-refs.md`) · probe 7 ไฟล์ใต้ `.aetox-rt/tmp/` (ตาม §7) ·
clone 2 ตัวใต้ `.aetox-rt/refs/` (ไม่เข้า git เพราะ `.gitignore:24`) · ไม่แตะ `D:\Aetox\Aetox`
(อ่าน `node_modules` ของ frontend อย่างเดียว) · ไม่แตะไฟล์งาน icon ของ agent อีกตัว
