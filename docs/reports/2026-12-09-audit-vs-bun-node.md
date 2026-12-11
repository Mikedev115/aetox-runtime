# Aetox Runtime — audit เทียบ Bun / Node / Deno และแผนไปให้ถึง "แทนได้จริง"

2026-12-09 · HEAD `c79b1df` + working tree วันนี้ (ยังไม่ commit) · เครื่อง MIKEDEV, Windows 11, 16 cores
runtimes ที่วัด: aetox-rt 0.1.0 (rebuild จาก tree นี้ด้วย `verify/build-windows.ps1`, exit 0) ·
node v22.23.2 · **bun 1.4.5** · **deno 2.9.8** (สองตัวหลังอยู่ใน `.tools/`)

กติกาของ report นี้: ตัวเลขทุกตัวในส่วน "วัดวันนี้" มาจากคำสั่งที่ผมรันเองในรอบนี้ ตัวเลขที่ยกมาจาก
report อื่นจะบอกที่มาและวันที่ ส่วนวิธีแก้ทุกข้ออ้างอิงสิ่งที่คู่แข่งทำจริง (ลิงก์อยู่ §8) ไม่ใช่เดา

---

## 0. สรุปสั้น

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

- **Core engine ดีกว่าที่ report เก่าบอก**: startup เท่า Bun แล้ว (22.2 vs 20.8 ms), เร็วกว่า Node 2.4× และ Deno 2.2×.
  AI SDKs (Anthropic, OpenAI, MCP SDK, zod, typescript 7) รัน output ตรงกับ Node ทุกบรรทัด
- **แต่ยัง "แทน Node/Bun" ไม่ได้** เพราะ blocker ระดับ I/O พื้นฐาน: `process.stdin` เป็น stub, stdout ถูกห่อเป็น JSON
  ทุกกรณี → **MCP stdio server รันไม่ได้** (ซึ่งเป็น use case หลักของ AI runtime), binary ที่ `compile` ออกมาพิมพ์ JSON,
  ไม่มี `run <script>` / `x <bin>` แบบ `bun run` / `bunx`
- **HTTP throughput 0.55× ของ Node** (thread ต่อ connection), **cold install 3.1× ของ npm**, **memory บนกราฟ 179 แพ็กเกจ 2.4 GB** ยังไม่ปิด
- **ไม่มี OS-level sandbox** — permission ทั้งหมดเป็น in-process check ขณะที่คู่แข่งสาย AI (Codex, Claude Code srt, Deno Sandbox, Cloudflare) ใช้ OS/VM boundary
- **ตัววัด compatibility ผิด**: `verify/node-surface.ps1` พิมพ์ 1069/1073 แต่ตัวเลขจริงคือ **1038/1073** และการนับชื่อ export ไม่ใช่สิ่งที่ Bun/Deno ใช้วัด —
  ทั้งคู่ใช้ **Node's own test suite** (Deno 2.8: 76.4%, Bun 1.3.14: 40.6% บน suite เดียวกัน 4,457 tests)

---

## 1. สิ่งที่ทำงานจริงแล้ว (verified วันนี้)

| ของ | คำสั่ง | ผล |
|---|---|---|
| build host + CLI | `pwsh -File verify/build-windows.ps1` | exit 0, snapshot 2,244,248 bytes ฝังใน binary |
| Windows gate | `pwsh -File verify/windows.ps1` | **WINDOWS GATE GREEN 12/12** (F2–F9, F11, F13, F23 tls-wire, F24 child-spawn 17 checks) |
| Go tests | `go test ./... -count=1` | exit 0, 7 packages ok |
| permission denials | gate F6 | `denied: env …`, `denied: fs …`, `denied: net …` — named error ไม่ hang |
| RSS kill | gate F7 | 9 pass, 1 killed `reason=rss`, host รอด |
| deterministic | gate F8 | 3 รอบ identical |
| AI SDK smoke (ดู §2.4) | `aetox-rt run … ai-smoke.mjs` | 5/5 บรรทัดตรงกับ Node และ Bun |
| `compile` | `aetox-rt compile -o hello-c.exe hello.ts` | exe 60.8 MB รันได้, exit 0 (Bun 1.4 Windows: 84.8 MB ตาม blog) |
| `--coverage` | `aetox-rt run --coverage=DIR hello.ts` | เขียน `lcov.info`, summary `lines-2/2 functions-1/1` |
| `-e` / `-p` / `--watch` | `fixtures/cli/verify/*.ps1` | 11/11 + 8/8 (จาก `2026-12-09-cli.md`, ไม่ได้รันซ้ำ) |
| WSL gate | `bash verify/check.sh` | 22/23, F18 golden drift (จาก `2026-12-09-gap-gates.md`, **ไม่ได้รันซ้ำ**) |

---

## 2. วัดวันนี้: 4 runtimes บนเครื่องเดียวกัน

### 2.1 Startup — median 30 runs (warmup 3), `startup_bench.py`

| ไฟล์ | aetox-rt | node | bun | deno |
|---|---|---|---|---|
| `hello.mjs` | **22.2 ms** | 53.3 ms | **20.8 ms** | 49.3 ms |
| `hello.ts` | **24.8 ms** | 84.7 ms (`--experimental-strip-types`) | **24.8 ms** | 53.7 ms |

→ ระดับ Bun แล้ว report เก่า (`2026-12-07-runtimes.md`: 310 ms) วัดบน WSL `/mnt/d` ซึ่งเป็น 9p filesystem ช้า —
ตัวเลขนั้น **ไม่ควรใช้อ้างอีก**

### 2.2 HTTP — `node:http` hello, Go load generator 50 keep-alive conns × 8 s, 2 รอบสลับลำดับ

| รอบ | aetox-rt | node | bun | deno | aetox ÷ node |
|---|---|---|---|---|---|
| 1 | 16,544 req/s | 29,933 | 19,621 | 26,916 | **0.55×** |
| 2 | 12,921 | 23,258 | 17,413 | 22,960 | **0.56×** |
| peak working set (รอบ 1) | 63.4 MB | 64.3 MB | 60.3 MB | 125.2 MB | |

ข้อจำกัด: load generator อยู่เครื่องเดียวกัน (แย่ง CPU) และเป็น Windows — Bun บน Windows แพ้ Node ในเทสนี้ ต้องวัดซ้ำบน Linux native

ต้นเหตุที่เห็นในโค้ด: server ทำ `std::thread::spawn` ต่อ connection (`rust/src/native.rs:5606`, `:5619`) แล้วส่งผลกลับผ่าน channel —
ไม่มี reactor (epoll/IOCP) เลย

### 2.3 Install — 7 deps (`@anthropic-ai/sdk openai @modelcontextprotocol/sdk zod vite typescript svelte`), `--ignore-scripts`, cache แยกต่อตัว

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

| | npm | bun | aetox-rt |
|---|---|---|---|
| cold (cache ว่าง) | **31.7 s** | 67.1 s | 98.4 s (**3.1× npm**) |
| warm (ลบ node_modules, คง cache) | 10.0 s | 13.0 s | **8.75 s** |
| ไฟล์ใน node_modules | 14,583 | 14,575 | 14,628 |

ข้อจำกัด: รันครั้งเดียว, ขึ้นกับ network; ตัวเลข Bun cold บน Windows ผิดปกติเทียบกับที่ Bun อ้าง (7× npm) — ต้องวัดซ้ำบน Linux

### 2.4 AI workload smoke — `ai-smoke.mjs`

เรียก Anthropic SDK + OpenAI SDK ผ่าน fake server (`node:http` ในไฟล์เดียวกัน), zod parse, สร้าง `McpServer` + register tool, import `typescript`

| | node | aetox-rt | bun |
|---|---|---|---|
| output | `anthropic pong / openai pong2 / zod true / mcp function / ts 7.0.2` | **ตรงทุกบรรทัด** | ตรงทุกบรรทัด |
| wall | 705 ms | 482 ms (job 407 ms, heap 20 MB) | 356 ms |

ข้อสังเกต: รันครั้งแรกหลัง install aetox ใช้ job 7,201 ms — ยังไม่ได้หาสาเหตุ (น่าจะเป็น cold disk/AV scan ของไฟล์ที่เพิ่งเขียน
แต่ **ไม่มี persistent code cache** ของ user module ด้วย: `rust/src/module.rs:217` cache เฉพาะ prelude ใน memory)

### 2.5 Blockers ที่เจอจากการใช้งานจริง

| # | เทส | node | aetox-rt |
|---|---|---|---|
| B1 | `echo abc \| run stdin.mjs` (`setEncoding` + `on('data')`) | `ABC` | `TypeError: process.stdin.setEncoding is not a function` — stdin คือ `{on(){}, resume(){}}` (`rust/src/js/prelude.js:923`) |
| B2 | **MCP stdio server** (`StdioServerTransport`) + ส่ง `initialize` | ตอบ JSON-RPC result | job จบ `ok:true` ใน 178 ms **ไม่ตอบอะไรเลย** |
| B3 | stdout ของ program | raw bytes | ห่อเป็น `{"ev":"out",…}` เสมอ — แม้แต่ exe จาก `compile` (`hello-c.exe` พิมพ์ JSON 3 บรรทัด) |
| B4 | `run dev` (script ใน package.json), `x vite` (เหมือน `bunx`/`npx`) | — | `unknown command "run-script"` / `"x"` — ไม่มี |
| B5 | `node:sqlite`, `node:repl`, `node:inspector`, `node:trace_events`, `node:wasi`, `node:sea` | มี | throw `aetox-rt does not implement …` ทั้ง 6 |

### 2.6 ตัววัด surface ผิด

`verify/node-surface.ps1:76` รวม `Have` ซึ่งนับชื่อที่ aetox export **เกิน** Node ด้วย (เช่น http2 Have 18 / Node 11):

    พิมพ์: surface: 1069/1073 names, 4 missing
    จริง:  Σ(Node − Gap) = 1073 − 35 = 1038/1073, เกิน 23 ชื่อถูกนับเป็นของที่มี

ชื่อที่ยังขาดจริง 35 ชื่อ: `repl` 7, `v8` 5, `timers` 4 (`active/enroll/unenroll/_unrefActive`), `net` 3, `tls` 3, `http` 3, `buffer` 2 (`File`, `resolveObjectURL`), อื่น ๆ 8
รายงาน `2026-12-09-surface.md` ที่บอก 1,058 ก็น่าจะเจอ bug เดียวกัน

### 2.7 ที่ยกมาจาก report วันนี้ (ไม่ได้รันซ้ำ)

| ของ | ตัวเลข | ที่มา |
|---|---|---|
| memory กราฟ 179 แพ็กเกจ | peak heap **2,386 MB**; ต้นเหตุแคบลงเหลือ `svelte-check` → `svelte-preprocess` = 1,733 MB (node 1.0 MB) | `2026-12-09-vm-realm.md` |
| `vite build` | node 90.62 s / aetox 111.17 s (+22.7%) — **ยังไม่วัดหลังแก้ fs** | `2026-12-09-capability-report.md` |
| fs ops หลังแก้ | stat 1.21×, readFile 1.34×, exists 0.64× ของ Node | `2026-12-09-fs-speed.md` |
| test runner 154 ไฟล์ | aetox 2.18 s vs bun 2.88 s vs node 61 s (2026-12-07, WSL) | `2026-12-07-runtimes.md` |

---

## 3. คะแนนรวม: "แทนได้แค่ไหน" ตอนนี้

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

| มิติ | สถานะ | evidence |
|---|---|---|
| Startup | **ระดับ Bun** ✅ | §2.1 |
| Test runner (หลายไฟล์) | ชนะ Bun (วัด 7 Dec) ✅ | §2.7 |
| AI SDKs / fetch / TS | ทำงาน ✅ | §2.4 |
| Agent protocol, grants, kill reasons, deterministic | **มี — คู่แข่งไม่มีครบแบบนี้** ✅ | gate F6–F9 |
| stdin / raw stdout / MCP stdio | **พัง** ❌ | §2.5 B1–B3 |
| Package scripts / bin runner | **ไม่มี** ❌ | B4 |
| HTTP server | 0.55× Node ❌ | §2.2 |
| Install cold | 3.1× npm ❌ (warm ชนะ ✅) | §2.3 |
| Memory กราฟใหญ่ | 2.4 GB ❌ | §2.7 |
| Node compatibility (วัดแบบคู่แข่ง) | **ยังไม่เคยวัด** ⚠️ | §2.6 |
| OS sandbox | **ไม่มี** ❌ | `grep` หา AppContainer/landlock/seccomp/JobObject ใน `rust/ internal/ cmd/` = 0 |
| Daemon / warm pool (SPEC R4) | **ไม่มี** ❌ | `internal/rtd` มีแค่ spawn + sampler |
| MCP server ในตัว (SPEC A1) | **ไม่มี** ❌ | `grep -i mcp` ไม่เจอใน code ที่เกี่ยว |

---

## 4. คู่แข่งทำอย่างไร (สิ่งที่ใช้เป็นแนวทาง)

### 4.1 วัด compatibility ด้วย test suite ของ Node เอง
- **Deno 2.8**: 76.4% (3,405/4,457) ของ Node test suite; Bun 1.3.14 บน suite เดียวกัน 40.6% (1,810); มี tracker รายวันแยก OS (node-test-viewer.deno.dev). Deno 2.9 ขยับ suite ไป Node 26.3.0
- วิธีของ Deno: vendor test จาก tarball ของ Node, ใช้ `config.jsonc` ระบุ `tests.parallel` / `ignore`, รันผ่าน `cargo test node_compat`
- **Bun 1.4**: vendor Node v26.3.0 `test/parallel` รันทุก commit, รายงานเป็น passing files ต่อโมดูล (เช่น fs 349/358, http 403/415, worker 116/157), ข้อมูลรวม 1,450 → 3,743 ไฟล์จาก 1.2 → 1.4

### 4.2 Startup
- **Deno 2.9**: 34.2 → 17.3 ms ด้วย lazy-load `node:` globals ออกจาก snapshot, V8 code cache สำหรับ ESM ที่ lazy-load, minified snapshot
- **Node**: `module.enableCompileCache()` / `NODE_COMPILE_CACHE` — V8 code cache บนดิสก์ ครอบ CJS/ESM/TS, invalidate ตาม absolute path + Node version, เขียนตอน exit, มีโหมด `readOnly`
- **Bun 1.4**: hello.js Linux 5.1 ms, Windows 15.5 ms (Node 26: 27.2 / 40.1 ms)

### 4.3 Install
- **Bun**: syscalls 165,743 vs npm 996,978 ต่อ install เดียวกัน; manifest cache เป็น binary format; อ่าน gzip ISIZE trailer เพื่อ preallocate; libdeflate; `hardlink` default บน Linux/Windows, `clonefile` บน macOS; network concurrency 64
- **Deno 2.8**: cold 3,319 → 906 ms (3.66×) ด้วย abbreviated packuments (`application/vnd.npm.install-v1+json`), resolve ขนาน, แยก decompress (CPU) กับ write (I/O) คนละ phase, libdeflater + preallocated buffer, ลด syscalls ตอน extract

### 4.4 Sandbox สำหรับ AI
- **Cloudflare Dynamic Workers**: V8 isolate "few milliseconds / few megabytes", `globalOutbound: null` = ไม่มี network by default, callback ดักทุก request เพื่อ inject credential (agent ไม่เห็น secret), capability ส่งเข้าเป็น RPC binding; **Code Mode** ให้ model เขียน TS ต่อ typed API แทน tool call ทีละครั้ง
- **Claude Code sandbox-runtime (srt)**: 2 boundaries — filesystem (write allow-only) + network (allow-only ผ่าน HTTP/SOCKS5 proxy + domain allowlist); Linux bubblewrap, macOS Seatbelt, Windows (alpha) dedicated account + WFP + write-restricted token; ลด permission prompts 84%
- **Codex Windows sandbox**: ปฏิเสธ AppContainer / Windows Sandbox / MIC; ใช้ write-restricted token + synthetic SID ACL บน workspace, ผู้ใช้ sandbox แยก 2 ตัว (offline ถูก firewall block outbound), runner ผ่าน `CreateProcessWithLogonW` → `CreateRestrictedToken` → `CreateProcessAsUserW`
- **Deno Sandbox**: Firecracker microVM ต่อ sandbox, secret เป็น placeholder ที่เติมเฉพาะ host ที่อนุญาต
- **Node**: `--permission` stable แล้ว แต่ doc เขียนเองว่า "does not protect against malicious code" และ symlink ออกนอก grant ได้ → ยืนยันว่า in-process permission อย่างเดียว **ไม่พอ** สำหรับ code ที่ AI เขียน
- **Audit**: Deno `DENO_AUDIT_PERMISSIONS` (JSONL), Node `--permission-audit` (diagnostics channel)

### 4.5 AI-facing DX
- Bun 1.4: `--cpu-prof-md`, `--heap-prof-md`, `--metafile-md` — report เป็น Markdown ให้ LLM อ่าน
- Deno 2.8: `--cpu-prof-md`

---

## 5. Architecture เป้าหมาย: Go = control plane, Rust = data plane

ยึด split เดิม (SPEC §3) เพราะคู่แข่งทั้งสามก็แยก "JS surface + thin native bridge" แบบเดียวกัน (`docs/design/best-path.md`)
สิ่งที่ต้องเปลี่ยนคือ **ของที่หายไปในแต่ละชั้น**:

```
                ┌──────────────── Go: aetox-rt (control plane) ────────────────┐
 agent / IDE ──▶│ CLI · MCP server (stdio+HTTP) · daemon `aetox-rt serve`      │
                │ scheduler + budgets · package manager · bundler (esbuild)    │
                │ OS sandbox launcher · egress proxy (allowlist + secret inject)│
                │ audit log JSONL · Node-test-suite runner                     │
                └───────┬──────────────────────────────────────────────────────┘
                        │ control: JSON-RPC บน fd/pipe แยก (ไม่ใช้ stdout ของ program)
                ┌───────▼──────── Rust: aetox-rtd (data plane, ใน OS sandbox) ─┐
                │ warm isolate pool จาก snapshot · per-isolate event loop       │
                │ I/O reactor (IOCP/epoll/kqueue) · raw stdio · code cache disk │
                │ grants = ชั้นที่ 1 (ชื่อ error ชัด) · capability bindings      │
                └───────────────────────────────────────────────────────────────┘
```

หลักการ 6 ข้อ:

1. **แยก channel**: program's stdin/stdout/stderr = raw bytes เหมือน Node เสมอ; event ของ agent (`job.*`) ไปทาง fd/pipe ที่สอง
   (หรือ `--events=<path>`). แก้ B1–B3 ทีเดียว และ MCP stdio ใช้ได้ — นี่คือ **decision ของเจ้าของ** เพราะเปลี่ยนสัญญา "stdout is JSON lines only" (§7 D1)
2. **Reactor ต่อ isolate thread** ใน Rust แทน thread ต่อ connection: `mio` (IOCP/epoll/kqueue) ขับ socket, stdin, child pipes, timers ใน loop เดียว —
   เหมือนที่ Deno ใช้ tokio และ h2 ที่เรามีอยู่ก็ใช้ trait ของ tokio อยู่แล้ว (`rust/Cargo.toml`)
3. **Warm pool + snapshot ใน daemon** (SPEC R4): Go daemon ถือ host processes ที่มี isolate อุ่นจาก snapshot รอไว้ → job ของ agent ไม่ต้องจ่าย process spawn
   (เป้าเท่า Cloudflare "few ms")
4. **Defense in depth**: grants ใน Rust = ชั้นที่ 1 (error ชัด, เร็ว); OS sandbox ที่ Go ใช้ตอน spawn host = ชั้นที่ 2 (Linux bubblewrap/landlock+seccomp,
   macOS Seatbelt, Windows write-restricted token + sandbox user + WFP ตาม Codex/srt); network ออกผ่าน egress proxy ของ Go เท่านั้น
5. **Capability, ไม่ใช่ ambient authority**: tool ของ agent เข้า isolate เป็น typed binding (RPC ไป Go), secret ถูก inject ที่ proxy — Code Mode pattern
6. **วัดด้วยของที่คู่แข่งวัด**: Node test suite เป็นตัวเลขหลักของ compatibility; benchmark รันบน Linux native + Windows ทั้งคู่

---

## 6. แผนงานและเกณฑ์ผ่าน (ทุกข้อ verify ได้ด้วยคำสั่ง)

ลำดับเรียงตาม "อะไรบล็อกการใช้งานจริงมากที่สุด" ก่อน

### P0 — ใช้แทน Node ในงาน AI ได้จริง

| # | งาน | วิธีที่ถูก (อ้างอิง) | เกณฑ์ผ่าน | ตอนนี้ |
|---|---|---|---|---|
| P0.1 | แก้ตัววัด surface | ใช้ `Σ(Node − Gap)` ไม่ใช่ `Σ Have` (`verify/node-surface.ps1:76`) | script พิมพ์ 1038/1073 ตรงกับตารางของมันเอง | พิมพ์ 1069 ❌ |
| P0.2 | Node test suite runner | vendor `test/parallel` + `test/common` ของ Node v22 (ตาม Node ที่เทียบ) แบบ Deno `config.jsonc`; รันบน aetox **และ** bun, deno ด้วย runner เดียวกัน | runner ออกตัวเลข 3 runtime บนเครื่องเดียวกัน, เป็น gate ที่ห้ามลด | ไม่มี |
| P0.3 | raw stdio + event channel แยก | หลักการ 1; stdin เป็น Readable จริงบน reactor | `echo abc \| aetox-rt stdin.mjs` → `ABC`; exe จาก compile พิมพ์ `hi 1` เปล่า | ❌ |
| P0.4 | MCP stdio | ตามจาก P0.3 | `initialize` round-trip ได้ JSON-RPC ตรงกับ Node (fixture §2.5 B2) + `tools/call add` → `3` | ไม่ตอบ ❌ |
| P0.5 | `aetox-rt run <script>` / `aetox-rt x <bin>` | อ่าน `scripts` ใน package.json, PATH = `node_modules/.bin`, shim `node` → aetox | `run dev` ของ vite project ขึ้น 200; `x tsc --version` ตรง Node | ไม่มี ❌ |
| P0.6 | `node:sqlite` | Rust crate (rusqlite bundled) หลัง grant `fs`; API ตาม `DatabaseSync` ของ Node | test ไฟล์ `sqlite` ของ Node suite ผ่านเท่า Bun (18/18 ตาม Bun 1.4) | throw ❌ |

### P1 — ระดับ Bun ด้านความเร็ว

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

| # | งาน | วิธีที่ถูก (อ้างอิง) | เกณฑ์ผ่าน | ตอนนี้ |
|---|---|---|---|---|
| P1.1 | HTTP reactor | หลักการ 2 | `node:http` hello ≥ 1.0× Node และ ≥ Bun บน **Linux native** และ Windows (load gen คนละ core) | 0.55× ❌ |
| P1.2 | Install cold | abbreviated packuments, resolve ขนาน, decompress/write แยก phase, libdeflate + ISIZE preallocate (Deno 2.8, Bun) | 7 deps cold ≤ npm, เป้าไกล ≤ Bun บน Linux | 3.1× npm ❌ |
| P1.3 | Persistent code cache | V8 code cache บนดิสก์ key = content hash + V8 version + flags (Node compile cache, Deno 2.9) | รันครั้งที่ 2 ของ ai-smoke ≤ Bun; ครั้งแรกหลัง install ≤ 2× ครั้งที่ 2 | 7.2 s → 0.48 s ⚠️ |
| P1.4 | Memory กราฟใหญ่ | heap snapshot ก่อน/หลัง `import("svelte-preprocess")` (ก้าวถัดไปที่ report เดิมระบุ); baseline Node ต้องรันจาก frontend dir | ≤ 1.5× Node บนกราฟเดียวกัน, cwd เดียวกัน | 2,386 MB ❌ |
| P1.5 | `vite build` | วัดซ้ำหลังแก้ fs ก่อนทำอะไรต่อ | median 3 รอบ ≤ Node, dist 375/375 identical | +22.7% (ก่อนแก้ fs) ⚠️ |
| P1.6 | รักษา startup | gate ใหม่จาก `startup_bench.py` | ≤ 1.1× Bun ทั้ง `.mjs` และ `.ts` | 1.07× / 1.00× ✅ |

### P2 — ดีกว่าคู่แข่งในงาน AI (จุดขาย)

| # | งาน | วิธีที่ถูก (อ้างอิง) | เกณฑ์ผ่าน |
|---|---|---|---|
| P2.1 | OS sandbox ชั้นที่ 2 | Linux bubblewrap หรือ landlock+seccomp; macOS Seatbelt; Windows write-restricted token + sandbox user + WFP (Codex, srt) | fixture escape: job ที่ไม่มี fs grant spawn child (grant `run`) แล้วอ่านไฟล์นอก workspace → ถูก OS ปฏิเสธ ทั้ง 3 OS |
| P2.2 | Egress proxy | HTTP + SOCKS5 proxy ใน Go, allowlist domain, ตรวจ resolved address (ตัด loopback/metadata), inject secret ที่ proxy (srt, Cloudflare) | job อ่าน `process.env` ไม่เห็น secret แต่ request ไป host ที่อนุญาตมี header ครบ; host อื่นได้ 403 ที่มีชื่อ |
| P2.3 | Daemon + warm pool | หลักการ 3 (SPEC R4) | job ผ่าน daemon p50 ≤ 5 ms, 2 agents ใน budget 1 GB (SPEC R4 finish line) |
| P2.4 | MCP server ในตัว | `aetox-rt mcp` เปิด `run_js` ตาม `docs/A1-TOOL-CONTRACT.md` + Code Mode (typed bindings) | Claude Code/Codex ต่อได้, `run_js` คืน `{ok,stdout,failure}` ตาม contract |
| P2.5 | Audit log | JSONL ทุก permission check (Deno), เปิดด้วย flag | ทุก denial ใน F6 มีบรรทัดใน log |
| P2.6 | LLM-readable reports | `--cpu-prof-md`, `--heap-prof-md` (Bun 1.4, Deno 2.8) | ไฟล์ Markdown ที่ระบุ top functions/allocations |

### Gate ที่ต้องเขียวตลอด (ห้ามถอย)
Windows 12/12 · WSL 23/23 (F18 รอเจ้าของตัดสิน re-baseline) · AI smoke 5/5 · startup ≤1.1× Bun · Node-suite pass count ไม่ลด

---

## 7. สิ่งที่เจ้าของต้องตัดสินใจ

| # | เรื่อง | ทางเลือก | ผมแนะนำ |
|---|---|---|---|
| D1 | stdout ของ program | (a) raw เหมือน Node + events ไป fd/pipe แยก (b) คง JSON แล้วเพิ่ม `--raw` | **(a)** — ถ้า default ยังเป็น JSON จะไม่มีวัน "แทน node" ได้ และ MCP stdio ต้องการ raw |
| D2 | Node version ที่เทียบ | v22 (ที่ใช้อยู่) หรือ v24/v26 (Bun/Deno ใช้ 26.3.0) | เริ่ม v22 ให้ตรงกับ gate เดิม, ขยับเมื่อผ่าน 70% |
| D3 | Windows sandbox ต้องการ admin ครั้งเดียว (sandbox user + firewall) | ยอม / ไม่ยอม | ยอม — ทั้ง Codex และ srt สรุปว่าไม่มีทางอื่นที่ block network จริง |
| D4 | F18 golden drift | re-baseline หรือดูว่าไฟล์ใหม่ใน harness ถูกต้อง | ค้างจาก report เดิม |

---

## 8. Sources

- Deno 2.8 — https://deno.com/blog/v2.8 (Node suite 76.4%, Bun 40.6%, install 3.66×)
- Deno 2.9 — https://deno.com/blog/v2.9 (startup 17.3 ms, techniques)
- Deno node-compat tracker — https://node-test-viewer.deno.dev/
- Deno node_compat runner README — https://deno.land/x/deno@v1.41.0/tools/node_compat/README.md
- Bun 1.4 — https://bun.com/blog/bun-v1.4 (per-module Node suite, startup, compile sizes, `-md` reports)
- Bun Node compat — https://bun.com/docs/runtime/nodejs-compat
- Bun install internals — https://bun.com/blog/behind-the-scenes-of-bun-install , https://bun.com/docs/pm/cli/install
- Node compile cache — https://nodejs.org/api/module.html
- Node permissions — https://nodejs.org/api/permissions.html
- Node SEA — https://nodejs.org/api/single-executable-applications.html
- Cloudflare Dynamic Workers — https://blog.cloudflare.com/dynamic-workers
- Cloudflare Code Mode — https://developers.cloudflare.com/agents/api-reference/codemode
- Claude Code sandboxing — https://www.anthropic.com/engineering/claude-code-sandboxing
- sandbox-runtime — https://github.com/anthropic-experimental/sandbox-runtime
- Codex Windows sandbox — https://openai.com/index/building-codex-windows-sandbox/
- Deno Sandbox — https://deno.com/blog/introducing-deno-sandbox

## 9. Reproduce

สคริปต์ที่ใช้วัดรอบนี้ copy ไว้ที่ `fixtures/audit/` (ยังไม่ได้ commit):

    python -I fixtures/audit/startup_bench.py 30                 # §2.1 (เขียน hello.* ข้างสคริปต์)
    go build -o load.exe ./fixtures/audit/load                    # §2.2 load generator (module แยก)
    <runtime> fixtures/audit/server.mjs <port>; load.exe http://127.0.0.1:<port>/ 50 8s
    # §2.4/§2.5: วาง ai-smoke.mjs, mcp-stdio.mjs ใน project ที่ install 7 deps ของ §2.3 แล้ว
    aetox-rt run --allow-fs=. --allow-net=127.0.0.1 --allow-env=* ai-smoke.mjs
    echo abc | aetox-rt run fixtures/audit/stdin.mjs

ก้าวถัดไปคือแปลงเป็น gate ใน `verify/` ตามเกณฑ์ §6
