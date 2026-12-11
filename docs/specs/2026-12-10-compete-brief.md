# บรีฟ — verdict เดียว, สองเลน, sandbox และ scoreboard ที่เลิกโกหก

Repo D:\Aetox\aetox-runtime · branch overnight/integration · HEAD 539af0c

พรอมพ์ให้เซสชั่น (บรรทัดเดียว):

     อ่าน docs/specs/2026-12-10-compete-brief.md แล้วทำตามในฐานะ orchestrator หยุดเมื่อ §7 ครบ แล้วเขียนรายงานตาม §8

## 1. โจทย์ และการตัดสินใจ

คำของคุณ: "คิดเผื่อตอนมันรันบิ้วรันเทส รันตรวจสอบอะไรพวกนี้ด้วยนะ"

"ฉลาด" ในที่นี้ = รูปของคำตอบ ไม่ใช่โมเดลในลูป ทุก tool คืน object เดียว:

    {ok, lane, ms, rss_peak, digest, failure{code, loc, message, api, alternative}}

digest = จำนวนผ่าน/ไม่ผ่าน + first failure เต็ม + ที่เหลือบรรทัดละอัน (กฎ SPEC §3.3 ขยายจาก test runner ไปทุก tool) + 5 บรรทัดรอบจุดพัง · lane = isolate | node

## 2. สถานะปัจจุบัน (อ่านก่อนเขียน)

MCP tool เดียว run_js — internal/mcpserver/tool.go:35, server.go:147; เกต verify/mcp-server.ps1 เขียว 10 ธ.ค.
test engine — internal/tests/tests.go (host เดียว, isolate ต่อไฟล์); F9 19/20, hosts=1/4; F10 esm 1,245 ms vs node 4,592
build — internal/bundle; F14 8/8 หน้า
contract — docs/A1-TOOL-CONTRACT.md §1/§2/§5; ตัวอย่าง §2 ค้าง (copyFileSync มีแล้ว · F15 ใช้ node:v8 Serializer)
เกตวันนี้ — Windows GREEN 15/15 (aetox-rt.exe sha256 F5048878…), WSL 22/23 (F18 ตาม D4)
ไม่มี: tool bridge (rust/src ไม่มี call_tool) · OS sandbox (verify/sandbox.sh ไม่มี; SPEC.md:101) · node lane (RUN-01.md:41) · loc ตอน kill (M7 แดง)

## 3. Done

verify/mcp-server.ps1 exit 0 และมี run_js, run_tests, run_build, run_node · verify/sandbox.sh exit 0 (หรือ exit 2 พร้อม finding) · mcp-agent.ps1 M7 PASS ถ้า ticket 4 ลง · windows GREEN · check.sh 22 passed/1 failed (F18) หรือดีกว่า · คอมมิตหนึ่งต่อ ticket

## 4. Tickets

V1 สาม tool ใน tools/list + schema ตรง contract — แตะ internal/mcpserver/tool.go, server.go, A1 §5+§6, verify/mcp-server.ps1 — พิสูจน์ เกตพิมพ์สามชื่อ, required fields = §6, ตัวอย่าง §2 อัปเดต
V2 run_tests ไดเรกทอรีเดียวหนึ่ง call — พิสูจน์ fixtures/esm 10/10; fixtures/isolation timeout 1s → 19 passed, 1 timeout, hosts=1; p50 3 call + RSS — อิง V1
V3 run_build — พิสูจน์ fixtures/bundle/svelte → 8/8 หน้า + พาธ out — อิง V1
V4 loc บน job.killed + 5 บรรทัด context — พิสูจน์ M7 PASS ×2 (frame ชี้ fixtures/worker_threads/spin.mjs:3); ถ้าไม่ได้ → ปิดเป็น finding ไม่ปลอม — อิง V2
N1 node lane ใต้ Job Object/process group + RSS + kill-tree — พิสูจน์ while(true){} timeout 500 → ฆ่า ≤700 ms; 400 MB ใต้ cap 256 → killed reason:rss; key เท่า run_js — อิง V1
N2 audit + replay ของ node lane — พิสูจน์ --audit มีบรรทัด lane + job record; replay ได้ stdout/exit เดิม — อิง N1
S1 verify/sandbox.sh preflight + escape fixtures — พิสูจน์ bwrap/unshare + สองด้าน (ในล้ม EACCES/EPERM, นอกผ่าน); bwrap ไม่มี = exit 2
S2 run-grant children + install scripts ใต้ bwrap — พิสูจน์ install 7 deps จบ, postinstall อ่านนอกล้ม, เวลาก่อน/หลัง — อิง S1
S3 Windows AppContainer spike 45 นาที — พิสูจน์ note ใน docs/notes/; ไม่เคลม
D1 ARENA §3 รับ K1/K5/K6/K7/K8 เป็น "ไม่แข่ง" พร้อมเลข (45.4% vs bun 76.4%, 1.32×/1.28×, 0.77×, 2.54×, 1.27×)

## 5. ห้ามขยับ

schema/ผล run_js · job.start ของ run/test/eval ทุกไบต์ · grant ลดได้ไม่เพิ่ม · threshold/golden/floor · ARENA §2 · protocol แก้ได้แค่ loc (V4) กับ A1 §6 (V1)

## 6. ไม่อยู่ในขอบเขต

AST/tree-sitter · virtual FS overlay · HTML→MD · SQLite · checkpoint/rollback · file tools/compaction/subagent — เพราะซ้ำชั้น harness หรือขัดกฎ SPEC §4.2; และ ห้ามอ้างเลข 3.7×–120× / 18× / ~16 tools เพราะไม่มีแหล่ง

## 7. กติกา/งบ

WSL build · หน้าต่างเงียบตอนวัด (ห้ามฆ่า llama-server/bookmind) · ห้าม push/tag/branch · คอมมิตต่อ ticket พร้อม Co-Authored-By: Aetox <325798566+Aetox-harness@users.noreply.github.com> · ticket ล้ม 3 ครั้ง = หยุด ticket · งบ 6 ชั่วโมง · ห้ามแตะ D:\Aetox\aetox

## 8. รายงาน

docs/reports/<วันที่>-compete-verify-tools.md — ต่อ ticket PASS/FAIL + คำสั่ง + ตัวเลข, เกตสองตัวบนต้นไม้สุดท้าย, สิ่งที่เหลือ, เรื่องที่รอคุณตัดสิน
