// Pictures made with Python: the person's own `python -I -c` against `aetox-rt py`.
//
//   node verify/bench/py-pictures.mjs [aetox-rt] [--rounds=9] [--think=700] [--only=card,qr]
//   PYTHON=/path/of/python3 node verify/bench/py-pictures.mjs ...
//
// Needs Pillow, qrcode, OpenCV and scikit-image; a job whose package is missing is
// left out. The rounds are interleaved. Each job prints the SHA-256 of the picture, and
// both ways have to give the same one.
import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(path.dirname(fileURLToPath(import.meta.url))));
const win = process.platform === 'win32', PYTHON = process.env.PYTHON ?? (win ? 'python' : 'python3');
const opt = (k, d) => process.argv.find((a) => a.startsWith(`--${k}=`))?.split('=')[1] ?? d;
const rt = process.argv.slice(2).find((a) => !a.startsWith('--')) ?? path.join(root, 'bin', win ? 'aetox-rt.exe' : 'aetox-rt');
const rounds = Number(opt('rounds', 9)), think = Number(opt('think', 700)), only = opt('only', '').split(',').filter(Boolean);
const env = { ...process.env, AETOX_PY_HOMES: process.env.AETOX_PY_HOMES ?? path.join(root, '.aetox-rt', 'python') };
const done = '\nimport hashlib; print(hashlib.sha256(bytes(out)).hexdigest())';
const JOBS = {
  card: ['a 1280x640 card with text, Pillow', 'PIL', `from PIL import Image, ImageDraw, ImageFont
import io
im = Image.linear_gradient('L').resize((1280, 640)).convert('RGB'); d = ImageDraw.Draw(im)
d.rounded_rectangle((80, 80, 1200, 560), 32, fill=(10, 10, 10))
d.text((140, 160), 'Aetox Runtime', font=ImageFont.load_default(96), fill='white')
d.text((140, 300), 'JavaScript, Python, Go, Rust', font=ImageFont.load_default(44), fill=(180, 180, 183))
b = io.BytesIO(); im.save(b, 'PNG'); out = b.getvalue()`],
  qr: ['a QR code, qrcode', 'qrcode', `import qrcode, io
b = io.BytesIO(); qrcode.make('https://mikedev115.github.io/aetox-runtime/').save(b); out = b.getvalue()`, '--with=pillow'],                      // an extra of qrcode, which does not say that it needs it
  photo: ['resize, blur and JPEG of a 1920x1080 photo, OpenCV', 'cv2', `import cv2, numpy as np
y, x = np.mgrid[0:1080, 0:1920]
im = np.dstack([(x * 255 // 1919), (y * 255 // 1079), ((x + y) % 256)]).astype(np.uint8)
im = cv2.GaussianBlur(cv2.resize(im, (1280, 720), interpolation=cv2.INTER_AREA), (0, 0), 3)
out = cv2.imencode('.jpg', im, [cv2.IMWRITE_JPEG_QUALITY, 90])[1].tobytes()`],
  effect: ['a swirl over a 640x640 picture, scikit-image', 'skimage', `import numpy as np
from skimage import transform, util
y, x = np.mgrid[0:640, 0:640]
out = util.img_as_ubyte(transform.swirl(((x // 40 + y // 40) % 2).astype(float), strength=6, radius=300)).tobytes()`, '--max-memory=2048MB'],                      // numpy and scipy each commit memory for every core
};
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms)), med = (v) => [...v].sort((a, b) => a - b)[v.length >> 1];
const once = (cmd, args) => new Promise((ok, no) => {
  const t = performance.now(), p = spawn(cmd, args, { env, windowsHide: true }); let out = '', err = '';
  p.stdout.on('data', (d) => (out += d)); p.stderr.on('data', (d) => (err += d));
  p.on('close', (c) => (c === 0 ? ok([performance.now() - t, out.trim()]) : no(new Error(err))));
});
for (const [id, [name, pkg, body, ...flags]] of Object.entries(JOBS)) {
  if (only.length && !only.includes(id)) continue;
  if (spawnSync(PYTHON, ['-I', '-c', `import ${pkg}`]).status) { console.log(`${id}: no ${pkg} here`); continue; }
  const code = body + done, [, want] = await once(PYTHON, ['-I', '-c', code]);
  await once(rt, ['py', `--python=${PYTHON}`, ...flags, '-c', code]);             // the package is prepared once, and not counted
  const s = spawn(rt, ['py', `--python=${PYTHON}`, ...flags, '--session'], { env, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'] });
  const lines = [], waiting = []; createInterface({ input: s.stdout }).on('line', (l) => { const w = waiting.shift(); w ? w(JSON.parse(l)) : lines.push(JSON.parse(l)); });
  const next = () => (lines.length ? Promise.resolve(lines.shift()) : new Promise((ok) => waiting.push(ok)));
  const same = (got, how) => { if (got !== want) throw new Error(`${id}, ${how}: another picture (${got})`); };
  let n = 0; const job = async () => { const t = performance.now(); s.stdin.write(`${JSON.stringify({ op: 'job.start', id: ++n, job: { code } })}\n`); const r = await next(), ms = performance.now() - t; same(r.stdout?.trim(), JSON.stringify(r).slice(0, 300)); return ms; };
  await next(); await job(); await sleep(think); await job();           // it learns what this job imports
  const plain = [], session = [], single = [];
  for (let i = 0; i < rounds; i++) {
    await sleep(think); session.push(await job());
    const a = await once(PYTHON, ['-I', '-c', code]); same(a[1], 'python'); plain.push(a[0]);
    const b = await once(rt, ['py', `--python=${PYTHON}`, ...flags, '-c', code]); same(b[1], 'one process'); single.push(b[0]);
  }
  s.stdin.end();
  console.log(`${id.padEnd(7)} python ${med(plain).toFixed(1).padStart(7)} ms   session ${med(session).toFixed(1).padStart(6)}   one process ${med(single).toFixed(1).padStart(7)}   n=${rounds}   ${name}`);
}
