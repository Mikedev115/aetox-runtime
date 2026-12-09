// Backpressure across a pipe, which is where a stream either works or hangs.
// Three shapes, because they fail differently:
//
//   * a Transform that answers synchronously — its write finishes inside the
//     call that started it, so the drain arrives before the pause is set;
//   * a writer that takes a millisecond per chunk — the ordinary case, where
//     the source must actually stop and start again;
//   * a write that fails — the pipeline must reject, not wait for a drain that
//     will never come.
//
// Every line is a count, so node and this runtime print the same bytes.
//
//   node fixtures/nodecompat/stream-backpressure.mjs
//   bin\aetox-rt.exe run fixtures/nodecompat/stream-backpressure.mjs
import { Readable, Transform, Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const CHUNK = 64 * 1024;
const COUNT = 16;
const block = Buffer.alloc(CHUNK, 65);
const say = (...a) => console.log(a.join(' '));

// A fresh array of buffers per case: `Readable.from` drains its iterable, and a
// shared one would leave the second case with nothing to read.
function input() {
  const out = [];
  for (let i = 0; i < COUNT; i++) out.push(Buffer.from(block));
  return out;
}

// ---- a synchronously-answering Transform ---------------------------------
{
  let seen = 0;
  let bytes = 0;
  const tr = new Transform({
    transform(c, e, cb) {
      seen++;
      cb(null, c);
    },
  });
  const sink = new Writable({
    write(c, e, cb) {
      bytes += c.length;
      cb();
    },
  });
  await pipeline(Readable.from(input()), tr, sink);
  say('sync transform chunks', seen, 'bytes', bytes);
}

// ---- a writer that pauses the source for real ----------------------------
{
  let writes = 0;
  let bytes = 0;
  const sink = new Writable({
    highWaterMark: 1024,
    write(c, e, cb) {
      writes++;
      bytes += c.length;
      setTimeout(cb, 1);
    },
  });
  await pipeline(Readable.from(input()), sink);
  say('slow sink writes', writes, 'bytes', bytes);
}

// ---- a write that fails --------------------------------------------------
{
  let err = null;
  const sink = new Writable({
    write(c, e, cb) {
      cb(new Error('write failed'));
    },
  });
  try {
    await pipeline(Readable.from(input()), sink);
  } catch (e) {
    err = e.message;
  }
  say('error path', err);
}

say('done');
