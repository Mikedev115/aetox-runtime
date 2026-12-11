// Zstd, both halves, the same way `roundtrip.mjs` does gzip and brotli: what is
// compared is the bytes that come back out, never the compressed form, because
// two zstd builds need not choose the same blocks for the same input.
//
//   node fixtures/zlib/zstd.mjs
//   .aetox-rt\z-dev\aetox-rt.exe run --allow-fs=D:\Aetox fixtures\zlib\zstd.mjs
//
// Every line below is printed identically by both runtimes, so the two outputs
// can be diffed: a line that differs is a disagreement about a fact Node owns.
// The one exception is by design and is labelled: `stream equals sync` is false
// on both, because a one-shot call knows its input's length and records it in
// the frame while a stream cannot (node reports the same pair).
import { createHash } from 'node:crypto';
import zlib from 'node:zlib';
import { Readable, Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const say = (...a) => console.log(a.join(' '));
const sha = (b) => createHash('sha256').update(b).digest('hex');
const K = zlib.constants;

// ---- the data ------------------------------------------------------------
const SIZE = 1024 * 1024;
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
// Random bytes from a rule, not from a clock: both runtimes must compress the
// same 256 kB, and incompressible data is the case a block encoder has to
// handle without a match.
function noise(n) {
  const b = Buffer.alloc(n);
  let x = 12345;
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) >>> 0;
    b[i] = (x >>> 16) & 0xff;
  }
  return b;
}
const big = filler(SIZE);
const empty = Buffer.alloc(0);
const noiseBuf = noise(256 * 1024);
const cases = [
  ['1mb', big, sha(big)],
  ['empty', empty, sha(empty)],
  ['noise', noiseBuf, sha(noiseBuf)],
];

// ---- one-shot ------------------------------------------------------------
// The compressed length is not printed: node's zstd and this one need not pick
// the same blocks, and a frame either decodes to the input or it does not.
for (const [name, data, want] of cases) {
  const packed = zlib.zstdCompressSync(data);
  const back = zlib.zstdDecompressSync(packed);
  say('roundtrip', name, back.length === data.length && sha(back) === want, 'frame', packed.length > 0);
}
say('1mb compresses', zlib.zstdCompressSync(big).length < big.length);

// The callback form answers the same bytes as the sync one, through the same
// codec: a promise, so the two runs wait for the same thing.
const viaCb = await new Promise((res, rej) =>
  zlib.zstdCompress(big, (e, o) => (e ? rej(e) : res(o)))
);
say('async frame', viaCb.length > 0);
// The callback form's own bytes are not compared with the sync form's: node's
// async call does not pledge the input's length and its sync call does, so the
// two frames differ there too. What the API promises is the bytes that come
// back out.
const backCb = await new Promise((res, rej) =>
  zlib.zstdDecompress(viaCb, (e, o) => (e ? rej(e) : res(o)))
);
say('async roundtrip', sha(backCb) === sha(big));

// `params`: a level and a checksum flag, which are the two the brief asks for.
{
  const packed = zlib.zstdCompressSync(big, {
    params: { [K.ZSTD_c_compressionLevel]: 9, [K.ZSTD_c_checksumFlag]: 1 },
  });
  // The checksum flag puts four bytes at the end of the frame; a frame without
  // it is four bytes shorter. That is the observable difference, and the
  // round trip proves the flag did not break the frame.
  const plain = zlib.zstdCompressSync(big, { params: { [K.ZSTD_c_compressionLevel]: 9 } });
  const back = zlib.zstdDecompressSync(packed);
  say(
    'params level+checksum',
    sha(back) === sha(big),
    'checksum bytes',
    packed.length - plain.length
  );
}

// ---- streams -------------------------------------------------------------
function chunked(buf, size = 65536) {
  const out = [];
  for (let i = 0; i < buf.length; i += size) out.push(buf.subarray(i, i + size));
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
  const packed = await through(big, zlib.createZstdCompress());
  const back = await through(packed, zlib.createZstdDecompress());
  say('stream roundtrip', back.length === big.length && sha(back) === sha(big));
  // The one-shot frame carries the input's length and this one cannot: node
  // answers `false` here too, and the two outputs are diffed line for line.
  say('stream equals sync', packed.equals(zlib.zstdCompressSync(big)));
}

// The classes, which are what `createZstdCompress` hands back.
{
  const stream = new zlib.ZstdCompress();
  say(
    'ZstdCompress class',
    typeof zlib.ZstdCompress === 'function',
    typeof zlib.ZstdDecompress === 'function',
    stream instanceof zlib.ZstdCompress
  );
  const parts = [];
  const sink = new Writable({
    write(chunk, enc, cb) {
      parts.push(Buffer.from(chunk));
      cb();
    },
  });
  await pipeline(Readable.from(chunked(big)), stream, sink);
  const back = await through(Buffer.concat(parts), zlib.createZstdDecompress());
  say('class roundtrip', sha(back) === sha(big));
}

// ---- a frame this runtime did not make -----------------------------------
// Node's own bytes for `the quick brown fox...`: one with the frame's content
// size, one with a checksum (level 19). A decoder that only reads what its own
// encoder wrote would fail here, and zstd frames travel between programs.
{
  const A = Buffer.from('KLUv/SAsYQEAdGhlIHF1aWNrIGJyb3duIGZveCBqdW1wcyBvdmVyIHRoZSBsYXp5IGRvZwo=', 'base64');
  const B = Buffer.from('KLUv/SQsYQEAdGhlIHF1aWNrIGJyb3duIGZveCBqdW1wcyBvdmVyIHRoZSBsYXp5IGRvZwo2Uml7', 'base64');
  const text = 'the quick brown fox jumps over the lazy dog\n';
  say('node frame', zlib.zstdDecompressSync(A).toString() === text);
  say('node frame with checksum', zlib.zstdDecompressSync(B).toString() === text);
  say('node frame by stream', (await through(A, zlib.createZstdDecompress())).toString() === text);
}

// ---- the constants -------------------------------------------------------
// A caller builds `params` out of these, so a wrong number is a wrong frame.
// Every `ZSTD_*` name, sorted, with its value: the two runtimes print the same
// list or one of them is lying about the ABI.
{
  const names = Object.keys(K)
    .filter((k) => k.startsWith('ZSTD'))
    .sort();
  const rows = names.map((n) => [n, K[n]]);
  say('constants', JSON.stringify(rows));
  const codes = Object.keys(zlib.codes).sort().map((n) => [n, zlib.codes[n]]);
  say('codes', JSON.stringify(codes));
}

// ---- a stream that is not a zstd frame -----------------------------------
// Node's code for this is `ZSTD_error_prefix_unknown` with errno 10 and zstd's
// own sentence; a caller that catches it branches on the code.
try {
  zlib.zstdDecompressSync(Buffer.from('this is not zstd'));
  say('error', 'none');
} catch (e) {
  say('error', e.code, e.errno, e.message);
}
try {
  zlib.zstdDecompressSync(empty);
  say('empty input', 'ok');
} catch (e) {
  say('empty input', 'threw', e.code);
}

say('done');
