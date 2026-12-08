// zlib: the gzip Vite asks for on every chunk while it reports sizes, and the
// inflate side a decompressing plugin would need. The bytes a compressor emits
// are its own (node's zlib and this runtime's miniz_oxide do not have to agree
// on the last bit), so the checks are round trips plus a vector that any correct
// gzip must produce — a gzip file node can read, and a gzip file node produced
// this runtime can read.
import zlib from "node:zlib";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

let failed = 0;
const check = (what, cond, extra) => {
  if (!cond) {
    console.log("FAIL " + what + (extra ? " (" + extra + ")" : ""));
    failed++;
  } else {
    console.log("ok   " + what);
  }
};

const text = "the quick brown fox jumps over the lazy dog\n".repeat(50);
const raw = Buffer.from(text);

const gz = zlib.gzipSync(raw);
check("gzip magic", gz[0] === 0x1f && gz[1] === 0x8b, gz[0] + "," + gz[1]);
check("gzip round trip", zlib.gunzipSync(gz).toString() === text);
check("gzip is smaller", gz.length < raw.length, raw.length + " -> " + gz.length);

const dz = zlib.deflateSync(raw);
check("deflate round trip", zlib.inflateSync(dz).toString() === text);
const dr = zlib.deflateRawSync(raw);
check("deflateRaw round trip", zlib.inflateRawSync(dr).toString() === text);
check("crc32", (zlib.crc32(raw) >>> 0).toString(16) === "6428ac68", (zlib.crc32(raw) >>> 0).toString(16));

// The callback form, which is the one `promisify(zlib.gzip)` turns into.
const cbSize = await new Promise((resolve, reject) => {
  zlib.gzip(raw, (err, out) => (err ? reject(err) : resolve(out.length)));
});
check("callback gzip", cbSize === gz.length, cbSize + " vs " + gz.length);

// A gzip file node itself wrote, read back here: the interoperability that
// matters, since a build tool may read a .gz a previous run produced.
const other = process.argv[2];
if (other && fs.existsSync(other)) {
  const theirs = fs.readFileSync(other);
  check("reads node's gzip", zlib.gunzipSync(theirs).toString() === text);
} else {
  console.log("skip reads node's gzip (no file argument)");
}

if (failed) {
  console.log("zlib: " + failed + " FAILED");
  process.exit(1);
}
console.log("zlib: all checks passed");
