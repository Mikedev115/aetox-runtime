# Fake timers: นาฬิกาปลอมอยู่ที่ host ตัวเดียว

`vi.useFakeTimers()` ทำให้ทุกเวลาที่โค้ดเทสต์เห็นมาจากนาฬิกาปลอมตัวเดียว: `setTimeout`,
`setInterval`, `setImmediate`, `Date` (constructor + `now`), `performance.now` และ
`process.hrtime` อ่านค่าจาก **นาฬิกาของ job ใน host (Rust)** ส่วน `process.nextTick` กับ
`queueMicrotask` ยังจริงเหมือน vitest

## 0. คำตัดสิน: host ไม่ใช่ JS

| | ที่วางนาฬิกา | `advanceTimersByTime` | Date/perf |
|---|---|---|---|
| ก่อนรอบนี้ | JS (`rust/src/js/vitest.js:982-1008`) | ลูป JS ไล่ queue ใน `Map` | แทน `Date.now` ตัวเดียว |
| รอบนี้ | **host** (`Job::fake_now`, `rust/src/host.rs:618-620`) | **native ตัวเดียว** (`cb_fake_tick`) | bit บนนาฬิกาเดียวกัน |

เหตุผลที่ host ปลอดภัยพอ และดีกว่า:

1. **ของที่ต้อง fake อยู่ที่ host อยู่แล้ว** — prelude ต่อ `setTimeout`/`setInterval`/
   `setImmediate` เข้า `N.timerAdd` (`rust/src/js/prelude.js:1412-1444`) และ `Date` ที่ prelude
   ติดตั้งคือ `AetoxDate` ที่อ่าน `N.now()` (`:4146-4162`) ส่วน `performance.now` อ่าน `N.perf()`
   (`:1349-1356`) ⇒ เปลี่ยนที่ `now_ms()`/`perf_ms()` ที่เดียว ได้ Date + performance + hrtime มาฟรี
   และ timer ที่ fake ก็คืองานเดียวกัน ไม่ใช่ queue ที่สอง
2. **JS ทำครบไม่ได้โดยไม่โกหก** — handle ที่ prelude คืนมี `ref`/`unref`/`refresh`/`_idleTimeout`
   ซึ่ง Node code อ่าน (`prelude.js:1368-1407`) ถ้า queue อยู่ใน JS ต้องเขียน handle ซ้ำอีกชุด
3. reentrancy/timeout ที่กลัว: ทางออกคือ **ตารางเดียว คนละคนหยิบ** — timer ที่ fake ติด
   `Timer.fake` (`host.rs:133`) ลูปหยิบเฉพาะตัวที่ไม่ fake (`module.rs:2229-2246`) และลูปอ่านเวลา
   ด้วย `real_now_ms()` ทุกจุด (`module.rs:2289, 2327, 2343`) ⇒ นาฬิกาที่หยุดนิ่งไม่ทำให้ลูปค้างหรือ
   spin และ timer จริงไม่ช้าลงแม้แต่ ns เดียวเมื่อไม่มีอะไรถูก fake
4. native tick ไม่ถือ borrow ข้ามการเรียก JS (`native.rs:4279-4360`: หยิบ → คลาย borrow → เรียก
   `__aetoxTimerFire`) และถ้า callback โยน exception จะหยุด tick ตรงนั้น ปล่อย exception ค้างให้
   ผู้เรียก (ไม่กลืน ไม่วนต่อ)

## 1. vitest 4.1.12 ทำอะไร — อ่านจาก source

| path:line (`vitest/dist/chunks/test.DNmyFkvJ.js`) | อ่านว่า |
|---|---|
| 3292-3301 | `toFake` default = `Object.keys(this._fakeTimers.timers)` ลบ `nextTick`/`queueMicrotask` |
| 2031-2090 | ตาราง `timers` ของ sinon สร้างจากชื่อที่ global **มีจริง**: setTimeout/clearTimeout/setInterval/clearInterval/Date + setImmediate/clearImmediate/hrtime/performance/requestAnimationFrame/cancelAnimationFrame/requestIdleCallback/cancelIdleCallback/Intl |
| 3293 | นาฬิกาเริ่มที่ `Date.now()` ตอน install |
| 3316-3322 | `setSystemTime`: fake time อยู่ → `clock.setSystemTime`; ไม่อยู่ → `mockDate` (fake Date เดี่ยว) |
| 3249 | `runOnlyPendingTimers()` = `clock.runToLast()` — **ไม่ใช่** `tick(0)` (ของเดิมเรียก `advanceTimers(0)`) |
| 2541-2553 | `tickAsync` **ไม่ tick inline**: schedule `doTick` ทั้งก้อนบน `originalSetTimeout` (macrotask จริง) แล้วค่อยอ่านนาฬิกา |
| 3271-3275 | `advanceTimersByTime` = `clock.tick`, `...Async` = `clock.tickAsync` |
| 1658-1690, 1700-1723 | ลำดับ: `callAt` → immediate ก่อน → `createdAt` → id |
| 1765-1769 | interval ถูกจัดใหม่เป็น `callAt += interval` (นับจากเวลาที่ถึงกำหนด ไม่ใช่จาก now) |
| 2734-2757 | `setSystemTime` เลื่อน `callAt`/`createdAt` ของทุก timer ตาม delta (timer เกาะระยะเดิม) |
| 3243-3246, 3265 | `runAllTimers`/`runAllTimersAsync` มี `loopLimit` 1000 แล้วโยน "Aborting after running 1000 timers" |
| 3349-3351 | ข้อความ error เมื่อยังไม่ fake: `"A function to advance timers was called but the timers APIs are not mocked. Call \`vi.useFakeTimers()\` in the test file first."` |
| 1877-1890 | install เขียนทับ global ทีละชื่อ (`_global[method] = clock[...]`) แล้ว uninstall คืนของเดิม |

## 2. ที่แก้

| ไฟล์ | อะไร |
|---|---|
| `rust/src/host.rs:133,141-145,618-620,872-899` | `Timer.fake`; `fake_on`/`fake_now`/`fake_base` + `FAKE_WALL`/`FAKE_PERF`/`FAKE_TIMERS`; `now_ms()` อ่านนาฬิกาปลอมเมื่อ `Date` ถูก fake, `real_now_ms()` = ทางเดิมเป๊ะ, `perf_ms()` ตามบิต |
| `rust/src/native.rs:4089-4110` | `timerAdd` รับธง `fake` เป็นอาร์กิวเมนต์ที่ 4; deadline นับจาก `fake_now` เมื่อ fake, จาก `real_now_ms()` เมื่อจริง |
| `rust/src/native.rs:4130-4412` | `fakeStart`/`fakeStop`/`fakeNow`/`fakeSetSystemTime`/`fakeTick`/`fakeNext`/`fakeLast`/`fakeCount` + `fake_pick`/`fake_live` |
| `rust/src/native.rs:6908-6915`, `:7078-7090` | ลงทะเบียนบน `__aetox` และใน `external_references()` (ลำดับต้องตรงกับ `install_bridge` ไม่งั้น "Unknown external reference" ตอน snapshot) |
| `rust/src/module.rs:2229-2246, 2289-2375` | ลูปหยิบเฉพาะ timer ที่ไม่ fake; เวลาของลูปเป็น `real_now_ms()` ทั้งหมด |
| `rust/src/js/prelude.js:1408-1457, 1478` | `addTimer(..., fake, frame)`; `__aetoxTimerAdd(kind, fn, ms, args)` สำหรับ timer ที่ fake (ใช้ registry/handle ชุดเดียวกับของจริง); frame callback รับ `N.perf()` |
| `rust/src/js/vitest.js:976-1341` | ทั้งส่วน: `defaultToFake`, `makeHostClock`, `makeJsClock` (route ที่ไม่มี `__aetox` — หน้า browser), `installFakeTimers`, `advanceTimers{,Async}`, `runOnlyPendingTimers{,Async}`, `runAllTimers{,Async}`, `advanceTimersToNextTimer{,Async}`, `clearAllTimers`, `setSystemTime`, `getMockedSystemTime`, `getRealSystemTime`, `getTimerCount`, `useRealTimers` |
| `fixtures/vitest-api/fake-timers.test.ts` | fixture ใหม่ 11 เทสต์ |

สิ่งที่ **ไม่** แตะ: `internal/browser/`, `internal/tests/dom.mjs`, `internal/bundle/`

## 3. ทางเดินของเวลา

```
setInterval(f, 1000)            → vitest.js wrapper (global ที่ถูกสลับ)
                                → prelude __aetoxTimerAdd('interval', f, 1000, [])
                                → N.timerAdd(id, 1000, repeat, fake=true)
                                → Timer { deadline: fake_now + 1000, fake: true }
vi.advanceTimersByTime(3000)    → advanceTimers → backend.tick(fake_now + 3000)
                                → N.fakeTick(target, false)          [1 native call]
                                     วน: fake_pick → fake_now = deadline → เลื่อน interval
                                        → __aetoxTimerFire(id)        [1 native→JS call ต่อ timer]
Date.now() / new Date()         → N.now() → Job::now_ms() → fake_now     (bit FAKE_WALL)
performance.now() / hrtime()    → N.perf() → Job::perf_ms() → fake_now - fake_base (bit FAKE_PERF)
vi.useRealTimers()              → คืน global ที่สลับไว้ทุกตัว + N.fakeStop() (ล้าง bit + ทิ้ง fake timer)
```

`toFake` เป็นชุดย่อยได้: ชื่อใน `ARM` (`setTimeout`/`setInterval`/`setImmediate`/`requestAnimationFrame`)
สลับ global เฉพาะชื่อที่ขอ, `clearTimeout`/`clearInterval`/`clearImmediate`/`cancelAnimationFrame`
สลับเป็นตัวที่ล้าง queue ของ backend, และ `Date`/`performance`/`hrtime` เป็นบิตบนนาฬิกา — ชื่อที่ไม่ขอ
ก็ไม่ถูกแตะ. `doNotFake` ตัดชื่อออกจาก default ได้เหมือน sinon.

## 4. fixture + A/B

```
bin\aetox-rt-tools.exe test --workers=1 fixtures\vitest-api\fake-timers.test.ts
cd D:\Aetox\Aetox\desktop\frontend
node node_modules\vitest\vitest.mjs run --root D:\Aetox\aetox-runtime\fixtures\vitest-api fake-timers.test.ts
```

| | ผล |
|---|---|
| aetox-rt | ไฟล์เดียว ผ่าน (11 เทสต์) |
| vitest 4.1.12 | `Tests 11 passed (11)` |

เทสต์ที่พิสูจน์ทีละข้อ: interval ยิงที่ +1000/+2000/+3000 แล้ว `clearInterval` หยุดจริง ·
`setImmediate` ยิงที่ 0 และไม่ยิงก่อน · `Date`/`new Date()`/`performance.now` ขยับ 3000 เท่ากัน ·
`toFake:['setTimeout']` แล้ว Date กับ setInterval ยังจริง · `runOnlyPendingTimers` รันจบที่ timer
ตัวสุดท้าย · tick sync รันในเทิร์นเดียว (await ใน callback ยังไม่ resume) · `...Async` ให้ promise
resume ระหว่างสอง timer · `setSystemTime` เลื่อนนาฬิกาโดย timer เกาะระยะเดิม · `setSystemTime`
เดี่ยวๆ fake แค่ Date · `nextTick`/`queueMicrotask` ยังจริง (await ได้โดยนาฬิกาไม่ขยับ) ·
`useRealTimers` คืน global เดิมทุกตัว + เวลาจริงเดินอีกครั้ง

พิสูจน์ว่า assertion ถูกวัดจริง: เปลี่ยน `toBe(2)` เป็น `toBe(99)` ชั่วคราว →
`ok:false "…expected 2 to be 99"` แล้วคืนไฟล์ → ผ่าน

## 5. done-test (รันจริง)

| ข้อ | คำสั่ง | ผล |
|---|---|---|
| 1 | `pwsh -File verify\build-windows.ps1` | ผ่าน (cargo build 2 pass + snapshot 2,439,080 bytes + go build) |
| 1 | fixture ข้างบน `--workers=1` | passed 1/1 ไฟล์ (11/11 เทสต์) |
| 2 | `aetox-rt-tools test --workers=1 --dom=auto src\test\gitPane.test.ts` (cwd frontend) | **PASS** (เดิมแดงที่ `re-reads on a timer while it is the tab in front`) |
| 3 | `go test ./internal/...` | ok ทุกแพ็กเกจ (bundle 1.569s, rtd 1.239s, tests 0.150s, ที่เหลือ cached) |
| 3 | `pwsh -File verify\windows.ps1` | **16 PASS · WINDOWS GATE GREEN** — F26/F27 วัดในหน้าต่างเดียวกัน ไม่ต้อง `-Only` |
| 4 | corpus `--workers=8 --dom=auto` | 592 ไฟล์ · passed **512** · failed 80 · timeouts 0 · killed 0 · wall **574,213 ms** · peak 453 MB |
| 4 | `node bench\parity.mjs` | same 512 · **vitest-green-we-red 38** · vitest-red-we-green 0 · both-red 42 · missing 0/0 · allowed 0 → **differing 38** (เกณฑ์ ≤ 47) |

F26 ไม่แย่ลง: `RATIO hello.mjs aetox-rt/node 0.41 · aetox-rt/bun 1.31 · hello.ts 0.32 / 1.34`
(ก่อนหน้า 0.42 / 1.58 / 0.30 / 1.62)

**ไฟล์ที่เปลี่ยนสถานะ (เทียบ `parity-automock2.ndjson` รอบ differing 47):**

| ทิศ | จำนวน | ชื่อ |
|---|--:|---|
| green → red | **0** | — |
| red → green | **10** | awake · brainPanel · browserKeepShown · browserPaneVisibility · glide · gitPane · limitWait · providerWait · thinkingClock · thoughtLine |

wall 566,767 → 574,213 ms (+1.3%), peak 472 → 453 MB — ในหน้าต่างที่เครื่องมีงานอื่น

## 6. ต้นทุน

วัดด้วย `.aetox-rt/tmp/fake-timers-cost.test.ts` (ไม่คอมมิต): 1000 `setTimeout` แล้ว
`vi.advanceTimersByTime(3000)` ครั้งเดียว

| | ค่า |
|---|---|
| native call จาก JS | **1** (`N.fakeTick`) |
| native → JS call | **1,000** (หนึ่งต่อ timer — จำเป็น เพราะ callback อยู่ใน JS) |
| เวลารวม | **1.453 ms / 1000 timers = 1.45 µs ต่อ timer** |
| allocation ตอนยิง | 0 ก้อนต่อ timer — argument คือ SMI (`v8::Number` ของจำนวนเต็มไม่สร้าง heap number) ที่เหลือคือ `timers.get(id)` หนึ่งครั้งใน JS |
| allocation ตอน arm | ~1.87 KB ต่อ timer (handle + map entry ฝั่ง JS + `Timer` ฝั่ง host + closure) |

ทางที่แพงคือ 1,000 native→JS call ซึ่งเลี่ยงไม่ได้ (ของเดิมเป็น 1,000 JS call ในลูป JS บวกการ
สแกน queue ทั้งก้อนต่อ timer หนึ่งตัว ⇒ O(n²): การ scan 1,000 ตัว × 1,000 รอบ)

## 7. ที่ยังต่างจาก vitest / ค้าง

| ของ | สภาพ |
|---|---|
| tie-break เวลาเดียวกัน | vitest เรียง `immediate` ก่อน `setTimeout(0)`; ที่นี่เรียงตามลำดับการ arm (seq) |
| exception ใน callback | vitest เก็บตัวแรกไว้แล้ว tick ต่อจนจบ; ที่นี่หยุดที่ตัวที่โยน ตัวที่เหลือยังค้าง armed |
| `advanceTimersByTime` กับ interval 0 | vitest ค้างไม่จบ; ที่นี่โยน error หลังยิงครบ 1,000,000 ครั้ง (กัน run ค้าง) |
| `requestIdleCallback`/`cancelIdleCallback`/`Intl` | รับชื่อใน `toFake` แต่ไม่ได้ fake (ไม่มีใน global ของ route host) |
| `performance.now()` | ที่นี่ = `fake_now − clock_base` (ต่อเนื่องกับค่าจริงตอน install ได้ทันที); vitest = 0 ที่ตอน install |
| route ที่ไม่มี `__aetox` (หน้า browser) | `makeJsClock` — queue อยู่ใน realm นั้น แทน `Date`/`performance` ใน realm, id เป็นตัวเลข; สัญญาเดียวกันแต่ไม่ใช่นาฬิกา host |
| เทสต์ที่ `await` timer ที่ fake | ไม่มีวัน resolve — เท่ากับ vitest (guard ของ `withTimeout` เป็น timer จริง จึงหมดเวลาและรายงานชื่อเทสต์) |
