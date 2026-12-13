# AETOX_TEST_GRANT — อ่านนอก project root เฉพาะเมื่อสั่ง

`aetox-rt test` เดิน host ด้วย grant = `[root]` (+ `DomRoot` เมื่อ DOM library อยู่นอก root)
ไฟล์เทสต์ที่อ่านไฟล์นอก root จึงถูกปฏิเสธ `starters.test.ts` อ่าน
`internal/command/presets` (35 เทสต์) และไม่เคยได้รัน

เจ้าของเลือกทาง (b) ใน §5 ของ `2026-12-13-shim-gaps.md`: env ของผู้รัน ไม่ใช่ grant ถึง git root
อัตโนมัติ — `D:\Aetox\Aetox\docs\internal` 406 MB เป็น private record และห้ามเปิดโดย default

## สิ่งที่ทำ

| ที่ | อะไร |
|---|---|
| `internal/tests/tests.go` | `TestGrantEnv`, `ParseTestGrant`, `suiteGrant`; `NewSuite`/`NewSuiteWith` คืน `(*Suite, error)` |
| `cmd/aetox-rt/main.go` | `suiteFor` ส่ง error ต่อ; usage ของ `test` มีบรรทัด `AETOX_TEST_GRANT=DIR[;DIR...]` |
| `internal/mcpserver/run_tests.go` | env เสีย = `invalid-arguments` ก่อนเริ่ม host |
| `internal/tests/tests_test.go` | 3 เทสต์ใหม่: parser, grant composition, env เสียถูกปฏิเสธ |

- คั่นด้วย `;` หรือ `,`, ตัดช่องว่าง, ค่าว่างข้าม
- `*` (หรือ entry ที่มี `*`) และ path relative = error ที่บอกชื่อ env และ entry ที่ผิด — ไม่ข้ามเงียบ
- ไม่ตั้ง env: grant = `[root]` เท่าเดิมเป๊ะ; ไม่รับ `*`; path ซ้ำถูกรวม
- อ่านที่ `NewSuiteWith` — ที่เดียวที่ประกอบ grant ทั้งเส้นทาง CLI และ mcp `run_tests`
- ไม่แตะ `run` หรือ default ของคำสั่งอื่น

## ตัวเลข `starters.test.ts` (11. jsdom ใน host, `--dom=auto`)

| กรณี | passed | failed | skipped | loadError |
|---|--:|--:|--:|---|
| ไม่ตั้ง env | 0 | 0 | 0 | `ENOENT: no such file or directory, stat 'D:\Aetox\Aetox\internal\command\presets'` |
| `AETOX_TEST_GRANT=D:\Aetox\Aetox\internal\command\presets` | **34** | **1** | 0 | — |

35 เทสต์ได้รัน ที่เหลือ 1 ตัวคือ jsdom gap: `'get clientWidth' called on an object that is not a valid instance of Element` (ไม่ใช่เรื่อง grant)
บรรทัดของ CLI เป็น verdict ระดับไฟล์: OFF = `code:"load"`, ON = `code:"tests"` (ไฟล์ล้ม 1 ไฟล์ ไม่ใช่ 1 เทสต์)

## ข้อที่พบระหว่างทาง

- ข้อความปฏิเสธวันนี้คือ `ENOENT: … stat '<path>'` ไม่ใช่ `aetox fs bridge: <path> is outside the project`
  ตามที่ note รอบก่อนบันทึก — ใน host route การปฏิเสธ fs ตอบเป็น ENOENT ต่อโปรแกรมที่ถูก sandbox
  (ข้อความ bridge เป็นของ browser route)
- `--allow-fs` ของ `test` (`main.go:611`) ป้อนแค่ runner ของไฟล์ plain ไม่ถึง suite host —
  จึงไม่ใช่ทางที่ใช้ได้สำหรับช่องนี้ และไม่ได้แก้ในรอบนี้
- browser route (`--dom=browser`) ยังผูกกับ `root` ใน `internal/browser/fsbridge.go` และไม่มีแนวคิด grant
  (ทั้ง `--allow-fs` และ env ใหม่ไม่ถึง) default `auto` ของ frontend ประกาศ `jsdom` จึงเป็น in-host
  ซึ่งเป็นเส้นทางที่ grant นี้แตะ
