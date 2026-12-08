# `--inspect`: a DevTools endpoint ที่ต่อกับ V8 inspector จริง

date: 2026-12-08
machine: MIKEDEV — Windows 11, pwsh 7
branch: `lane/inspector` (จาก checkpoint `a4272aa`)
runtime: `bin/aetox-rt.exe` ที่บิลด์จาก worktree นี้, `-TargetDir C:\Users\phrms\.cargo\target-aetox-inspector`

## 1. สิ่งที่ทำได้ — `fixtures/inspector/cdp.mjs`

client เขียน WebSocket เองบน `net` (Node ไม่มี ws client) แล้วขับโปรแกรมหนึ่งรอบ.

```
> node fixtures\inspector\cdp.mjs
PASS 5 without --inspect nothing listens on 9229 — connect answered ECONNREFUSED; run exited 0
PASS 1 /json/list has exactly 1 target with a webSocketDebuggerUrl — [{"description":"aetox-rt instance","devtoolsFrontendUrl":"devtools://devtools/bundled/js_app.html?experiments=true&v8only=true&ws=127.0.0.1:9229/devtools/page/c915e6f9-5357-4256-8e96-263e17020ee9","devtoolsFrontendUrlCompat":"devtools://devtools/bundled/inspector.html?experiments=true&v8only=true&ws=127.0.0.1:9229/devtools/page/c915e6f9-5357-4256-8e96-263e17020ee9","faviconUrl":"https://nodejs.org/static/images/favicons/favicon.ico","id":"c915e6f9-5357-4256-8e96-263e17020ee9","title":"target.mjs","type":"node","url":"file:///D:/Aetox/wt-inspector/fixtures/inspector/target.mjs","webSocketDebuggerUrl":"ws://127.0.0.1:9229/devtools/page/c915e6f9-5357-4256-8e96-263e17020ee9"}]
PASS --inspect-brk stops before the first line of the target — nothing printed yet, stopped at ./fixtures\inspector\target.mjs:11 (reason Break on start)
PASS 2 Runtime.evaluate 6*7 returns 42 — result.value = 42
PASS 4a setBreakpointByUrl resolves to a location — {"id":5,"result":{"breakpointId":"1:7:0:./fixtures\\inspector\\target.mjs","locations":[{"scriptId":"4","lineNumber":7,"columnNumber":14}]}}
PASS 4b Debugger.paused arrives on the breakpoint line — paused at ./fixtures\inspector\target.mjs:7, wanted ./fixtures\inspector\target.mjs:7
PASS 3 Profiler.stop returns a profile with nodes — 3 nodes, 11 samples, functions ["(root)","(program)","add"]
PASS 4c after resume the program prints its own output and exits 0 — exit 0, stdout ["first=5","second=42","target done"]

8 passed, 0 failed
```

รันสามรอบติดกันได้ 8/8 ทุกรอบ (ไม่มีการแกว่ง).

`target.mjs` หาบรรทัดที่ต้องหยุดจาก marker `cdp:breakpoint` ในไฟล์เอง ไม่ใช่เลขบรรทัดที่ฝังไว้ —
แก้โปรแกรมแล้ว breakpoint ขยับตาม.

## 2. `curl` ขณะโปรแกรมถูกหยุดอยู่

`CDP_HOLD_MS=8000` ทำให้ client ค้างไว้ที่ breakpoint ระหว่างนั้นค่อย curl:

```
> curl.exe -s http://127.0.0.1:9229/json/list
[{"description":"aetox-rt instance","devtoolsFrontendUrl":"devtools://devtools/bundled/js_app.html?experiments=true&v8only=true&ws=127.0.0.1:9229/devtools/page/2c19505c-9e7d-4230-ae37-9f90121d62df","devtoolsFrontendUrlCompat":"devtools://devtools/bundled/inspector.html?experiments=true&v8only=true&ws=127.0.0.1:9229/devtools/page/2c19505c-9e7d-4230-ae37-9f90121d62df","faviconUrl":"https://nodejs.org/static/images/favicons/favicon.ico","id":"2c19505c-9e7d-4230-ae37-9f90121d62df","title":"target.mjs","type":"node","url":"file:///D:/Aetox/wt-inspector/fixtures/inspector/target.mjs","webSocketDebuggerUrl":"ws://127.0.0.1:9229/devtools/page/2c19505c-9e7d-4230-ae37-9f90121d62df"}]

> curl.exe -s http://127.0.0.1:9229/json/version
{"Browser":"aetox-rt/0.1.0","Protocol-Version":"1.1","V8-Version":"15.8.0"}
```

`/json` ให้ผลเหมือน `/json/list` ทุกไบต์.

## 3. ไม่มี `--inspect` = ไม่มีพอร์ต

อยู่ใน PASS 5 ข้างบน: `bin\aetox-rt.exe run fixtures\inspector\target.mjs` แล้วต่อ 9229 ได้
`ECONNREFUSED`, ตัวโปรแกรม exit 0.

## 4. client ที่ไม่มาต่อ ไม่ทำให้ช้ากว่าเดิม

```
plain      min/median: 20.3 / 22.1 ms      (5 รอบ)
--inspect  min/median: 24.4 / 26.6 ms      (5 รอบ)
```

ส่วนที่เพิ่มคือการสร้าง inspector session กับ bind socket ครั้งเดียว — ไม่มีการรอ client.
และ client ที่ต่อแล้วหายไปขณะโปรแกรมถูกหยุด ก็ทำให้โปรแกรมรันต่อจนจบ exit 0
(`Debugger.resume` ที่ส่งให้ตัวเองเมื่อ socket ปิด).

## 5. `--inspect-brk` ที่ไม่มีใครมาต่อ

ไม่ค้างตลอดกาล: รอ `min(timeout/2, 10s)` แล้วบอกที่ stderr แล้วรันต่อ.

```
> bin\aetox-rt.exe --inspect-brk run --timeout=4s fixtures\inspector\target.mjs
(ระหว่างรอ: curl /json/list -> HTTP 200)
Debugger listening on ws://127.0.0.1:9229/devtools/page/18a56662-e54a-45c4-8317-d9b425459253
For help, see: https://nodejs.org/en/docs/inspector
aetox-rt: --inspect-brk: no debugger attached after 2000 ms, starting anyway
{"v":0,"ev":"job.start","id":1}
{"v":0,"ev":"out","id":1,"text":"first=5"}
{"v":0,"ev":"out","id":1,"text":"second=42"}
{"v":0,"ev":"out","id":1,"text":"target done"}
{"v":0,"ev":"job.result","id":1,"ok":true,"ms":2020,"peak_heap_mb":2,"runtime":"aetox-rt 0.1.0"}
exit code: 0
```

## 6. ของเดิมยังเขียว

```
> bin\aetox-rt.exe test --timeout=10s fixtures\esm\
{"v":0,"ev":"report","total":10,"passed":10,"failed":0,"timeouts":0,"killed":0,...}

fixtures\vm\basic.mjs    identical to node: True (6 lines)
fixtures\crypto\basic.mjs identical to node: True (9 lines)
fixtures\crypto\asym.mjs  identical to node: True (3 lines)
```

## ไฟล์ที่แก้

| ไฟล์ | อะไร |
|---|---|
| `rust/src/inspector.rs` | ใหม่ — ทั้งฝั่ง socket (HTTP + RFC 6455) และฝั่ง isolate (`V8Inspector`, session, pump) |
| `rust/src/main.rs` | `mod inspector;`, ถอด `--inspect`/`--inspect-brk` ออกจาก argv ก่อน `run` จะอ่าน, เปิด listener ก่อนสร้าง job |
| `rust/src/host.rs` | `attach` หลังสร้าง isolate, `context_created` + `wait_for_debugger` ก่อน `run`, `detach` ก่อนทิ้ง isolate |
| `rust/src/module.rs` | `before_entry()` ก่อน evaluate entry module, `drain(scope)` ใน event loop |
| `fixtures/inspector/target.mjs` | โปรแกรมเป้าหมาย |
| `fixtures/inspector/cdp.mjs` | client + 8 การตรวจ |

`rust/Cargo.toml` **ไม่ต้องแก้**: `v8 158.0.0` เปิด `pub mod inspector` ไว้แล้ว ไม่มี feature gate.

## สามอย่างที่ V8 บังคับ และถ้าพลาดจะเงียบทั้งอัน

1. **context group ต้องไม่ใช่ 0.** `V8InspectorImpl::getContext(groupId, contextId)` ขึ้นต้นด้วย
   `if (!groupId || !contextId) return nullptr;` — ต่อ session ด้วย group 0 แล้วทุกอย่างที่ต้องใช้
   context จะพังหมด: `setBreakpointByUrl` คืน `locations: []` เฉย ๆ, `Debugger.paused` มาพร้อม
   `callFrames: []`, `Runtime.evaluate` ตอบ "Cannot find default execution context". ใช้ `1`.
2. **trust level ต้องเป็น `FullyTrusted`.** `v8-inspector-session-impl.cc` สร้าง agent ของ
   Profiler / HeapProfiler / Schema ไว้ใน `if (m_clientTrustLevel == kFullyTrusted)` เท่านั้น —
   session แบบ untrusted ตอบ `Profiler.start` ด้วย `"'Profiler.start' wasn't found"`.
3. **`auxData` ของ context ต้องมี `isDefault` และต้อง implement `ensureDefaultContextInGroup`.**
   `Runtime.evaluate` เรียก `client()->ensureDefaultContextInGroup()` ทุกครั้งที่ไม่ได้ระบุ
   `contextId`; คืน empty = "Cannot find default execution context".

อีกสองอันที่เจอระหว่างทาง: session ต้องถูก drop **ก่อน** inspector (ลำดับ field ใน `Owned`) ไม่งั้น
โปรเซสตายใน `mutex.cc` ตอนจบ; และ `schedule_pause_on_next_statement` ให้ pause ที่มี frame จริง
ขณะที่ breakpoint ที่ line 0 ของ entry script ไปตกในฟังก์ชันที่ถูก hoist (`--inspect-brk` จึงใช้ตัวแรก).

## ยังไม่ได้ทำ

- **`console.log` ของโปรแกรมไม่ขึ้นใน DevTools console.** มันเป็น native callback ที่เขียน JSON
  ลง stdout ตรง ๆ ไม่ผ่าน console delegate ของ V8 จึงไม่มี `Runtime.consoleAPICalled`. งานที่ต้องทำ:
  ส่งต่อจาก native `console` เข้า `V8Inspector::console_api_message` ด้วย.
- **`--inspect` ใช้ได้กับ `run` เท่านั้น** ไม่ครอบ `test` / `--host` (หลาย job ต่อโปรเซส) และไม่มี
  `SIGUSR1` แบบ Node.
- **หนึ่ง session ต่อโปรเซส.** `/json/list` แสดง 1 target เสมอ (ตรงกับ Node ที่มี isolate เดียว);
  client ใหม่ที่ต่อเข้ามาจะแทนที่ตัวเก่า.
- **การ dispatch ขณะโปรแกรมกำลังรัน** ใช้ `IsolateHandle::request_interrupt` และ path นี้ทดสอบแล้ว
  ระหว่างพัฒนา (โปรแกรมที่วน timer อยู่ ตอบ `Runtime.evaluate` = 42 ขณะรัน) แต่ `cdp.mjs` ไม่ได้
  ตรวจ path นี้ เพราะ flow ที่ต้องการทั้งหมดเกิดตอนโปรแกรมถูกหยุด.
- `Debugger.setBreakpoint` ที่ระบุ `scriptId` ตรง ๆ ใช้ได้ แต่ยังไม่มีใน fixture.
