// A 5 MB file streamed two ways: `createReadStream` + `pipeline` into
// `createWriteStream`, and `fs.promises.open` read a chunk at a time. Every
// line is a fact one runtime prints and the other must print identically, so
// a difference in chunking, in `bytesRead`, or in the shape of an error is a
// diff and not a paragraph.
//
//   node fixtures/vite/check-streams.mjs
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox\aetox-runtime fixtures/vite/check-streams.mjs
//
// Run from the repository root: the paths below are resolved against the
// working directory, which both runtimes then resolve the same way.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { Transform, Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const dir = path.resolve('fixtures/vite/.wtest/streams');
const SIZE = 5 * 1024 * 1024;
const src = path.join(dir, 'src.bin');
const dst = path.join(dir, 'dst.bin');
const say = (...a) => console.log(a.join(' '));

// The same bytes in both runtimes, from a rule rather than from Math.random:
// a hash of two different files would compare equal only by accident.
function filler(n) {
  const b = Buffer.alloc(n);
  let x = 0x12345678;
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) >>> 0;
    b[i] = (x >>> 16) & 0xff;
  }
  return b;
}

fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(src, filler(SIZE));

// ---- createReadStream -> createWriteStream, through a counter -------------
{
  let chunks = 0;
  const counter = new Transform({
    transform(chunk, enc, cb) {
      chunks++;
      cb(null, chunk);
    },
  });
  const rs = fs.createReadStream(src);
  const ws = fs.createWriteStream(dst);
  await pipeline(rs, counter, ws);
  const st = await fsp.stat(dst);
  const h = createHash('sha256');
  for await (const chunk of fs.createReadStream(dst)) h.update(chunk);
  say('stream chunks', chunks, 'bytesRead', rs.bytesRead, 'bytesWritten', ws.bytesWritten);
  say('stream file size', st.size, 'sha256', h.digest('hex'));
}

// ---- the same file through a file handle, one read at a time --------------
{
  const fh = await fsp.open(src, 'r');
  const st = await fh.stat();
  const buf = Buffer.alloc(65536);
  const h = createHash('sha256');
  let reads = 0;
  let bytes = 0;
  for (;;) {
    const r = await fh.read(buf, 0, buf.length, null);
    if (r.bytesRead === 0) break;
    reads++;
    bytes += r.bytesRead;
    h.update(buf.subarray(0, r.bytesRead));
  }
  await fh.close();
  say('handle stat', st.size, 'isFile', st.isFile());
  say('handle reads', reads, 'bytesRead', bytes, 'sha256', h.digest('hex'));
}

// ---- readSync/closeSync, the blocking half ------------------------------
{
  const fd = fs.openSync(src, 'r');
  const buf = Buffer.alloc(65536);
  let bytes = 0;
  for (;;) {
    const n = fs.readSync(fd, buf, 0, buf.length, null);
    if (n === 0) break;
    bytes += n;
  }
  const st = fs.fstatSync(fd);
  fs.closeSync(fd);
  say('sync fd size', st.size, 'bytesRead', bytes);
}

// ---- a path that is not there -------------------------------------------
{
  const gone = path.join(dir, 'nope.bin');
  let err = null;
  try {
    await pipeline(fs.createReadStream(gone), new Writable({ write(c, e, cb) { cb(); } }));
  } catch (e) {
    err = e;
  }
  say('missing is error', err !== null);
  if (err) {
    say('missing code', err.code, 'syscall', err.syscall);
    // The sentence zlib, libuv and every Node release spell the same way. The
    // path is checked as a shape rather than printed: node prints it with the
    // separator of the machine, and the two runs must not depend on that.
    const shape = /^ENOENT: no such file or directory, open '.+'$/.test(err.message);
    say('missing message shape', shape);
  }
}

// ---- a handle on a path that is not there -------------------------------
{
  let err = null;
  try {
    await fsp.open(path.join(dir, 'nope.bin'), 'r');
  } catch (e) {
    err = e;
  }
  say('open missing code', err && err.code, 'syscall', err && err.syscall);
}

fs.rmSync(dir, { recursive: true, force: true });
say('done');
