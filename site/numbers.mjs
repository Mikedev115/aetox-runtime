// Every number of the site. Texts are [English, Thai].
// ours: docs/reports/2026-12-25-lanes.md. others: the report named in `from`.
// A row: [work, detail, before, after, unit, CPU before, CPU after, the tool before if not the group's, its logos]
// tool, about: logos of icons.mjs, for what the text does not name.
export const ours = [
  { id: 'python', tool: 'python', name: ['Python', 'Python'], text: ['A job that imports numpy, against python alone. Windows uses CPython 3.13.', 'งานที่ import numpy เทียบกับ python ปกติ บน Windows ใช้ CPython 3.13'], rows: [
    [['In a session, Windows', 'ใน session บน Windows'], ['The next process is ready before the job comes', 'process ถัดไปเปิดรอไว้ก่อนงานมาถึง'], 283, 5.7, 'ms'],
    [['Jobs back to back, Windows', 'งานต่อกันทันที บน Windows'], ['No pause between two jobs', 'ไม่มีช่วงพักระหว่างงาน'], 283, 23, 'ms'],
    [['One at a time, Windows', 'สั่งทีละครั้ง บน Windows'], ['From a terminal, in the sandbox', 'จาก terminal และอยู่ใน sandbox'], 283, 248, 'ms'],
    [['In a session, Linux', 'ใน session บน Linux'], ['Python 3.14 and numpy of Ubuntu', 'Python 3.14 และ numpy ของ Ubuntu'], 56.2, 2.7, 'ms'],
    [['Jobs back to back, Linux', 'งานต่อกันทันที บน Linux'], ['The same Python', 'Python ตัวเดียวกัน'], 56.2, 2.4, 'ms'],
    [['One at a time, Linux', 'สั่งทีละครั้ง บน Linux'], ['The sandbox costs no time here', 'แถวนี้ sandbox ไม่ทำให้ช้าลง'], 56.2, 56.0, 'ms'],
    [['In a session, a virtual environment', 'ใน session ใช้ virtual environment'], ['Linux, Python 3.12, numpy from pip', 'Linux, Python 3.12, numpy จาก pip'], 231.5, 12.7, 'ms'],
    [['Back to back, a virtual environment', 'งานต่อกัน ใช้ virtual environment'], ['The same environment', 'environment เดียวกัน'], 231.5, 16.4, 'ms'],
    [['One at a time, a virtual environment', 'สั่งทีละครั้ง ใช้ virtual environment'], ['The same environment', 'environment เดียวกัน'], 231.5, 171.1, 'ms'],
  ] },
  { id: 'pictures', tool: 'python', about: ['python', 'opencv'], name: ['Pictures', 'งานสร้างภาพ'], text: ['Pictures made with Python, in a session, on Windows, v0.4.1, 26 Dec 2026. The picture is the same to the byte.', 'สร้างภาพด้วย Python ใน session บน Windows, v0.4.1, 26 ธ.ค. 2026 ได้ภาพเหมือนกันทุก byte'], rows: [
    [['A card with text', 'ภาพโพสต์ที่มีข้อความ'], ['1280 × 640 PNG, Pillow', 'PNG ขนาด 1280 × 640, Pillow'], 254.4, 105.5, 'ms'],
    [['A QR code', 'QR code'], ['The qrcode package', 'package qrcode'], 263.2, 40.0, 'ms'],
    [['Resize and blur a photo', 'ย่อและเบลอรูป'], ['1920 × 1080 to a JPEG, OpenCV', 'จาก 1920 × 1080 เป็น JPEG, OpenCV'], 396.9, 91.4, 'ms'],
    [['A swirl effect', 'ใส่ effect บิดภาพ'], ['640 × 640, scikit-image', '640 × 640, scikit-image'], 894.1, 638.1, 'ms'],
  ] },
  { id: 'tests', tool: 'vitest', about: ['js', 'vitest'], name: ['JavaScript tests', 'Test ของ JavaScript'], text: ['Against the vitest of each project.', 'เทียบกับ vitest ของแต่ละ project'], rows: [
    [['165 test files', '165 ไฟล์'], ['Next.js', 'Next.js'], 30.9, 25.1, 's', 374, 84, 'vitest', ['next']],
    [['13 test files', '13 ไฟล์'], ['SvelteKit', 'SvelteKit'], 1.4, 0.4, 's', 5.5, 1.1, 'vitest', ['svelte']],
    [['7 test files', '7 ไฟล์'], ['SvelteKit', 'SvelteKit'], 1.8, 0.6, 's', 4.5, 1.2, 'vitest', ['svelte']],
    [['2 test files', '2 ไฟล์'], ['React', 'React'], 2.4, 1.2, 's', 7.4, 1.8, 'vitest', ['react']],
    [['One file with a DOM', '1 ไฟล์ที่ใช้ DOM'], ['A big Svelte app', 'แอป Svelte ตัวใหญ่'], 12.5, 3.9, 's', 21.3, 8.6],
    [['One plain file', '1 ไฟล์ธรรมดา'], ['The same app', 'แอปเดียวกัน'], 3.1, 1.6, 's', 4.4, 1.2, 'vitest', ['svelte']],
    [['One React file', 'React 1 ไฟล์'], ['Next.js', 'Next.js'], 1.8, 0.6, 's', 2.5, 1.0],
  ] },
  { id: 'check', tool: 'svelte', about: ['ts', 'svelte'], name: ['Type check', 'Type check'], text: ['Against svelte-check or tsc of the project, after an edit.', 'เทียบกับ svelte-check หรือ tsc ของ project หลังแก้โค้ด'], rows: [
    [['After an edit', 'หลังแก้โค้ด'], ['A big Svelte app', 'แอป Svelte ตัวใหญ่'], 50.5, 5.9, 's', 73, 11],
    [['The first time', 'ครั้งแรก'], ['The same app', 'แอปเดียวกัน'], 50, 22, 's'],
  ] },
  { id: 'rust', tool: 'rust', name: ['Rust', 'Rust'], text: ['Against cargo alone.', 'เทียบกับ cargo ปกติ'], rows: [
    [['A new checkout', 'checkout ใหม่'], ['4 dependencies that another project has built', '4 dependency ที่ project อื่นเคย build'], 8.9, 2.8, 's', 40.3, 2.3],
    [['Edit and build, a big program', 'แก้แล้ว build โปรแกรมใหญ่'], ['This runtime itself, MSVC', 'ตัว runtime นี้เอง ใช้ MSVC'], 6.6, 5.3, 's'],
    [['Edit and build, a small program', 'แก้แล้ว build โปรแกรมเล็ก'], ['GNU toolchain', 'ใช้ GNU toolchain'], 0.80, 0.68, 's', 0.61, 0.69],
  ] },
  { id: 'go', tool: 'go', name: ['Go', 'Go'], text: ['Against go alone.', 'เทียบกับ go ปกติ'], rows: [
    [['Edit, and one test', 'แก้แล้วรัน 1 test'], ['A package of 210,000 lines', 'package 210,000 บรรทัด'], 7.9, 6.5, 's', 39.1, 21.3],
    [['Another test, nothing edited', 'รัน test อื่น ไม่ได้แก้โค้ด'], ['The same package', 'package เดียวกัน'], 1.8, 1.0, 's', 4.4, 4.2],
    [['Another test, nothing edited', 'รัน test อื่น ไม่ได้แก้โค้ด'], ['A small package', 'package เล็ก'], 0.65, 0.37, 's', 1.9, 1.0],
  ] },
  { id: 'memory', tool: 'vitest', about: ['next', 'svelte'], name: ['Memory', 'หน่วยความจำ'], text: ['The peak of all processes together.', 'ยอดสูงสุดของทุก process รวมกัน'], rows: [
    [['165 test files', 'test 165 ไฟล์'], ['Next.js', 'Next.js'], 2.5, 0.9, 'GB', 0, 0, 'vitest', ['next']],
    [['Type check', 'Type check'], ['A big Svelte app', 'แอป Svelte ตัวใหญ่'], 3.4, 1.1, 'GB', 0, 0, 'svelte'],
  ] },
  { id: 'slower', tool: 'go', about: ['go', 'ts'], name: ['What got slower', 'งานที่ช้าลง'], text: ['The price of a faster second run.', 'แลกมากับการที่รอบถัดไปเร็วขึ้น'], rows: [
    [['Go: edit, and one test', 'Go: แก้แล้วรัน 1 test'], ['A small package, with -count=1', 'package เล็ก ใช้ -count=1'], 0.75, 0.87, 's', 2.2, 1.8],
    [['The first type check', 'Type check ครั้งแรก'], ['A small project; two others: 2.6 to 3.0 and 3.0 to 3.1 s', 'project เล็ก อีกสอง project: 2.6 เป็น 3.0 และ 3.0 เป็น 3.1 s'], 3.1, 6.3, 's', 0, 0, 'ts'],
  ] },
];

const V5 = ['v0.3.5, 24 Dec 2026', 'v0.3.5, 24 ธ.ค. 2026'], V4 = ['v0.3.4, 24 Dec 2026', 'v0.3.4, 24 ธ.ค. 2026'], D16 = ['v0.3.2, 16 Dec 2026', 'v0.3.2, 16 ธ.ค. 2026'];
const N = 'node 22', B = 'bun 1.4.5', M = 'node MCP';
// [work, detail, unit, when, [name, value]..., 'up' when more is better, logos if not the group's first]
export const others = [
  { id: 'start', about: ['js', 'ts'], name: ['Starting and running', 'เริ่มและรัน'], from: 'docs/releases/v0.3.5.md', rows: [
    [['Start a one-line .mjs', 'เริ่มไฟล์ .mjs บรรทัดเดียว'], 'ms', V5, [[B, 25.3]], 22.4],
    [['Start a one-line .ts', 'เริ่มไฟล์ .ts บรรทัดเดียว'], 'ms', V5, [[B, 25.8]], 22.7],
    [['A script that loads the AI SDKs', 'script ที่โหลด AI SDK'], 'ms', V4, [[B, 225], [N, 468]], 170, '', ['openai', 'anthropic']],
  ] },
  { id: 'mcp', about: ['mcp', 'node'], name: ['An agent’s session', 'session ของ agent'], from: 'docs/releases/v0.3.5.md', rows: [
    [['Start the MCP server', 'เปิด MCP server'], 'ms', V4, [[M, 188]], 9.3],
    [['First call', 'คำสั่งแรก'], 'ms', V5, [[M, 4.8]], 3.1],
    [['A small call after it', 'คำสั่งเล็ก ๆ ถัดไป'], 'ms', V5, [[M, 1.65]], 1.13],
    [['First call with a new package (zod)', 'คำสั่งแรกที่ใช้ package ใหม่ (zod)'], 'ms', V5, [[M, 93.7]], 9.0],
    [['A new isolate per call, with zod', 'isolate ใหม่ทุกคำสั่ง ใช้ zod'], 'ms', V5, [['node vm', 70.7]], 15.6],
    [['Memory while waiting', 'หน่วยความจำตอนรอ'], 'MB', V5, [[M, 55.3]], 5.6],
    [['Memory after its calls', 'หน่วยความจำหลังรันคำสั่ง'], 'MB', V5, [[M, 46.7]], 8.4],
  ] },
  { id: 'server', about: ['node', 'npm'], name: ['A web server and npm install', 'Web server และ npm install'], from: 'docs/reports/2026-12-16-http-and-k8.md', rows: [
    [['node:http, 50 connections', 'node:http 50 connections'], 'req/s', D16, [[B, 42194], ['deno 2.9.8', 33386], [N, 32842]], 70827, 'up'],
    [['Memory of that server', 'หน่วยความจำของ server นั้น'], 'MB', D16, [[B, 59.5], [N, 63.0], ['deno 2.9.8', 121.6]], 30.5],
    [['Install 7 AI packages, cold', 'ติดตั้ง 7 package แบบไม่มี cache'], 's', D16, [['npm', 18.0], [B, 66.9]], 14.3, '', ['npm']],
    [['The same, with a cache', 'งานเดียวกัน แบบมี cache'], 's', D16, [['npm', 7.4], [B, 10.3]], 4.5, '', ['npm']],
  ] },
  { id: 'behind', about: ['vite', 'node'], name: ['Where it is behind', 'จุดที่ยังแพ้'], from: 'docs/ARENA.md', rows: [
    [['vite build', 'vite build'], 's', ['9 Dec 2026', '9 ธ.ค. 2026'], [[N, 90.6]], 111.2],
    [['Node’s own tests that pass', 'ชุด test ของ Node ที่ผ่าน'], '%', ['December 2026', 'ธันวาคม 2026'], [[B, 76.4]], 45.4, 'up'],
  ] },
];

// The race: [name, command before, command after, before, after, unit, how many times slower (or, under 1, faster) it plays,
// the tool before, what it is about]
export const race = [
  [['Python + numpy', 'Python + numpy'], 'python job.py', 'aetox-rt py job.py', 283, 5.7, 'ms', 14, 'python', ['python', 'numpy']],
  [['Type check', 'Type check'], 'svelte-check', 'aetox-rt check .', 50.5, 5.9, 's', 1 / 12, 'svelte', ['ts', 'svelte']],
  [['Rust', 'Rust'], 'cargo build', 'aetox-rt cargo build', 8.9, 2.8, 's', 1 / 2, 'rust', ['rust']],
  [['165 tests', '165 ไฟล์ test'], 'vitest run', 'aetox-rt test .', 30.9, 25.1, 's', 1 / 7, 'vitest', ['next', 'vitest']],
  [['Go', 'Go'], 'go test -run TestX', 'aetox-rt go test -run TestX', 7.9, 6.5, 's', 1 / 2, 'go', ['go']],
];

// Large figures of the first page: [figure, what, from, to, id on the numbers page, logos]
export const stats = [
  ['50×', ['faster Python jobs with numpy, in a session', 'งาน Python + numpy เร็วขึ้น ใน session'], '283 → 5.7 ms', 'python', ['python', 'numpy']],
  ['8.5×', ['faster type check after an edit, big Svelte app', 'type check หลังแก้โค้ดเร็วขึ้น แอป Svelte ใหญ่'], '50.5 → 5.9 s', 'check', ['svelte', 'ts']],
  ['20×', ['faster to open than a node MCP server', 'เปิดเร็วกว่า MCP server ของ node'], '188 → 9.3 ms', 'mcp', ['mcp', 'node']],
  ['9.9×', ['less memory than a node MCP server, waiting', 'ใช้หน่วยความจำน้อยกว่า MCP server ของ node ตอนรอ'], '55.3 → 5.6 MB', 'mcp', ['mcp', 'node']],
  ['4.5×', ['less CPU for 165 test files', 'ใช้ CPU น้อยลง กับ test 165 ไฟล์'], '374 → 84 s', 'tests', ['next', 'vitest']],
  ['3.1×', ['faster Rust build in a new checkout', 'build Rust ใน checkout ใหม่เร็วขึ้น'], '8.9 → 2.8 s', 'rust', ['rust']],
  ['2.8×', ['faster than node to load the AI SDKs', 'โหลด AI SDK เร็วกว่า node'], '468 → 170 ms', 'start', ['openai', 'anthropic', 'node']],
  ['1.7×', ['more requests per second than bun', 'รับ request ต่อวินาทีมากกว่า bun'], '42,194 → 70,827', 'server', ['bun', 'node']],
];
