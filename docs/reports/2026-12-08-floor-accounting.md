# ที่ไปของ 15 ms ต่อไฟล์

date: 2026-12-08
machine: MIKEDEV — Windows 11, 16 cores, NTFS
runtime: aetox-rt 0.1.0 + `bin/aetox-rt.exe` และ `target/release/aetox-rtd.exe` ที่บิลด์จาก working tree นี้
corpus: `D:\Aetox\Aetox\desktop\frontend\node_modules\aria-query`, 154 ไฟล์
command: `aetox-rt test --timeout=60s --allow-fs=<frontend> <aria-query>`, cwd = frontend
raw: `.aetox-rt/tmp/floor-accounting.txt` (`AETOX_TIMING=1`)

## ห้ารอบ

| รอบ | wall (ms) | host job-total (ms) | host teardown (ms) | CLI job-wall (ms) |
|---|---|---|---|---|
| 1 (cold) | 9 753.1 | 686.8 | 52.3 | 2 605.2 |
| 2 | 2 634.2 | 680.3 | 51.4 | 2 590.9 |
| 3 | 2 624.5 | 652.8 | 52.9 | 2 584.3 |
| 4 | 2 653.1 | 651.5 | 51.6 | 2 601.8 |
| 5 | 2 642.0 | 637.5 | 53.5 | 2 587.0 |

median ของสี่รอบ warm = **2 642 ms**, 17.2 ms/ไฟล์. รอบแรกช้าเพราะ cache ของดิสก์ยังเย็น.

## บัญชีของรอบ warm สุดท้าย (2 642 ms)

| ก้อน | ms | % |
|---|---|---|
| host job-total (154 job) | 637.5 | 24.1 |
| host teardown (ทิ้ง isolate, 154 ครั้ง) | 53.5 | 2.0 |
| ช่องว่างระหว่าง CLI ส่ง job กับ host เริ่ม/จบ job | 1 896.0 | 71.8 |
| host spawn + close (run-wall − job-wall) | 38.9 | 1.5 |
| เริ่ม/จบโปรเซส CLI (wall − run-wall) | 16.1 | 0.6 |
| **รวม** | **2 642.0** | **100** |

เจ็ดสิบสองเปอร์เซ็นต์ของกำแพงไม่ได้อยู่ในงานและไม่ได้อยู่ที่การทิ้ง isolate.

## ต้นตอ

`rust/src/main.rs:117` ให้ลูปหลักของ host รอคำสั่งด้วย `recv_timeout(10ms)` และกวาด event
เฉพาะตอนที่รอบนั้นวนกลับมา (`:176-189`). ผลคือ

- บรรทัด `job.result` ถูกเขียนลง stdout ช้าได้ถึง 10 ms หลัง job จบ (CLI จึงรู้ผลช้า),
- `Ev::Done` ถูกอ่านช้าเท่ากัน ลูปจึงยังไม่ว่างรับ `job.start` ถัดไป.

สองก้อนนี้เกิดคนละครั้งต่อไฟล์ ค่าเฉลี่ยรวม ~12–13 ms ตรงกับช่องว่างที่วัดได้ (1 896 / 154 = 12.3 ms).
host มีเธรดต่อ job อยู่แล้ว (`:114`) และส่ง `Ev::Done` ก่อนทิ้ง isolate จึงไม่ได้ทิ้ง isolate กันคอขวด —
teardown ทั้ง 154 ครั้งรวมกันเพียง 53.5 ms.

## สิ่งที่ตามมา

- การแก้ที่ตรงต้นตอคือทำให้ลูปหลักรอ event แบบ blocking แทนการ poll 10 ms: บรรทัดผลลัพธ์ออกทันที
  และ job ถัดไปเริ่มทันที. lanes=2 ในขั้นที่ 4 ยังต้องมีเพื่อซ่อน job-total + teardown (~4.5 ms/ไฟล์)
  ไม่ใช่เพื่อซ่อน 15 ms.
- เพดานล่างที่เป็นไปได้ที่ lanes=2 คือ (637.5 + 53.5) / 154 ÷ 2 + overhead ≈ 2.3–2.5 ms/ไฟล์
  ถ้าลูปไม่ poll แล้ว; ตัวเลขนี้ยังไม่วัด
