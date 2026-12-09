// zlib, both halves: the one-shot call and the stream. Every line is a hash of
// what came back out, never of what went in compressed — a deflate stream is
// its own implementation's bytes (node's zlib and this runtime's miniz_oxide
// need not agree on the last bit), so the fact worth comparing is that the
// bytes which come out are the bytes that went in.
//
//   node fixtures/zlib/roundtrip.mjs
//   bin\aetox-rt.exe run fixtures/zlib/roundtrip.mjs
import { createHash } from 'node:crypto';
import zlib from 'node:zlib';
import { Readable, Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const SIZE = 1024 * 1024;
const say = (...a) => console.log(a.join(' '));

// The same 1 MB in both runtimes, from a rule and not from a clock. Prose with
// a counter every 61 bytes: compressible, so "the compressed form is smaller"
// is a fact rather than a comment, and not so regular that a compressor would
// have nothing to do.
function filler(n) {
  const b = Buffer.alloc(n);
  const line = 'the quick brown fox jumps over the lazy dog\n';
  let x = 0x9e3779b9;
  for (let i = 0; i < n; i++) {
    if (i % 61 === 0) {
      x = (Math.imul(x, 1664525) + 1013904223) >>> 0;
      b[i] = (x >>> 24) & 0xff;
    } else {
      b[i] = line.charCodeAt(i % line.length);
    }
  }
  return b;
}
const sha = (buf) => createHash('sha256').update(buf).digest('hex');
const data = filler(SIZE);
const want = sha(data);
say('input bytes', data.length, 'sha256', want);

const same = (label, buf) => say(label, buf.length === data.length && sha(buf) === want);

// ---- one-shot ------------------------------------------------------------
same('gzip', zlib.gunzipSync(zlib.gzipSync(data)));
same('gzip callback', zlib.gunzipSync(await new Promise((res, rej) => zlib.gzip(data, (e, o) => (e ? rej(e) : res(o))))));
same('deflate', zlib.inflateSync(zlib.deflateSync(data)));
same('deflateRaw', zlib.inflateRawSync(zlib.deflateRawSync(data)));
same('brotli', zlib.brotliDecompressSync(zlib.brotliCompressSync(data)));
same('unzip', zlib.unzipSync(zlib.gzipSync(data)));
say(
  'compressed smaller',
  zlib.gzipSync(data).length < data.length,
  zlib.deflateSync(data).length < data.length,
  zlib.brotliCompressSync(data).length < data.length
);

// ---- streams -------------------------------------------------------------
// 1 MB fed as 64 kB chunks: sixteen writes into the codec and whatever comes
// back out of it, which is the shape `createGzip` exists for.
function chunked(buf) {
  const out = [];
  for (let i = 0; i < buf.length; i += 65536) out.push(buf.subarray(i, i + 65536));
  return out;
}
async function through(input, ...streams) {
  const parts = [];
  const sink = new Writable({
    write(chunk, enc, cb) {
      parts.push(Buffer.from(chunk));
      cb();
    },
  });
  await pipeline(Readable.from(chunked(input)), ...streams, sink);
  return Buffer.concat(parts);
}

{
  const gz = await through(data, zlib.createGzip());
  say('stream gzip compressed bytes', gz.length > 0);
  same('stream gzip', zlib.gunzipSync(gz));
}

{
  const packed = await through(data, zlib.createDeflate());
  same('stream deflate', zlib.inflateSync(packed));
}

{
  // Round trip through both streaming halves: compress with `createGzip`,
  // decompress with `createGunzip`, and compare with the input.
  const gz = await through(data, zlib.createGzip());
  const back = await through(gz, zlib.createGunzip());
  say('stream gunzip bytes', back.length, 'sha256', sha(back) === want);
}

{
  const br = await through(data, zlib.createBrotliCompress());
  const back = await through(br, zlib.createBrotliDecompress());
  say('stream brotli bytes', back.length, 'sha256', sha(back) === want);
}

{
  // `createUnzip` reads the format off the data: a gzip member either way.
  const gz = await through(data, zlib.createGzip());
  const back = await through(gz, zlib.createUnzip());
  say('stream unzip bytes', back.length, 'sha256', sha(back) === want);
}

say('done');
