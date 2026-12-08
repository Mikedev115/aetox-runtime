// crypto, as Vite and `ws` need it: the digests themselves, the streaming
// shape, the one-shot `crypto.hash` Vite's getHash calls, and the Buffer methods
// a build reads asset bytes with. Every expected value here was produced by node
// 22.23.2 (`node fixtures/vite/check-crypto.mjs` prints the same lines), so a
// change in the hash, the encoding or the update path fails this file.
import crypto from "node:crypto";

let failed = 0;
const eq = (what, got, want) => {
  if (got !== want) {
    console.log("FAIL " + what + ": got " + JSON.stringify(got) + " want " + JSON.stringify(want));
    failed++;
  } else {
    console.log("ok   " + what + " = " + JSON.stringify(got));
  }
};

eq("md5 abc", crypto.createHash("md5").update("abc").digest("hex"), "900150983cd24fb0d6963f7d28e17f72");
eq("sha1 abc", crypto.createHash("sha1").update("abc").digest("hex"), "a9993e364706816aba3e25717850c26c9cd0d89d");
eq(
  "sha256 abc",
  crypto.createHash("sha256").update("abc").digest("hex"),
  "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
);
eq(
  "sha384 abc",
  crypto.createHash("sha384").update("abc").digest("hex"),
  "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
);
eq(
  "sha512 abc",
  crypto.createHash("sha512").update("abc").digest("hex"),
  "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
);
eq(
  "sha512-256 abc",
  crypto.createHash("sha512-256").update("abc").digest("hex"),
  "53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23"
);
eq("sha1 abc base64", crypto.createHash("sha1").update("abc").digest("base64"), "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=");
eq("empty md5", crypto.createHash("md5").digest("hex"), "d41d8cd98f00b204e9800998ecf8427e");
eq(
  "utf8 input",
  crypto.createHash("sha256").update("héllo").digest("hex"),
  "3c48591d8d098a4538f5e013dfcf406e948eac4d3277b10bf614e295d6068179"
);
eq(
  "one-shot crypto.hash",
  crypto.hash("sha256", "hello", "hex"),
  "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
);
eq("hex input", crypto.createHash("sha256").update("616263", "hex").digest("hex"), crypto.createHash("sha256").update("abc").digest("hex"));

// Streaming: the same digest whether the bytes arrive at once or in pieces,
// which is what a hasher over a chunked stream depends on.
const whole = crypto.createHash("sha256").update("x".repeat(1000)).digest("hex");
const streamed = crypto.createHash("sha256");
for (let i = 0; i < 10; i++) streamed.update("x".repeat(100));
eq("streamed equals whole", streamed.digest("hex"), whole);

const h = crypto.createHash("sha256").update("a");
const c = h.copy();
eq("copy continues", h.update("b").digest("hex"), crypto.createHash("sha256").update("ab").digest("hex"));
eq("copy is independent", c.update("c").digest("hex"), crypto.createHash("sha256").update("ac").digest("hex"));

let threw = null;
try {
  crypto.createHash("nope");
} catch (e) {
  threw = e.code;
}
eq("unknown algorithm throws", threw, "ERR_OSSL_EVP_UNSUPPORTED");

const listed = crypto.getHashes();
eq("getHashes lists md5", listed.includes("md5"), true);
eq("getHashes lists sha256", listed.includes("sha256"), true);

// Buffer.compare is how Vite tests an asset for a Git LFS pointer.
const prefix = Buffer.from("oid sha256:");
eq("Buffer.compare mismatch", Buffer.from("oid sha257:").compare(prefix), 1);
eq("Buffer.compare match", Buffer.from("oid sha256:abc").subarray(0, prefix.length).compare(prefix), 0);
eq("Buffer.compare shorter", Buffer.from("oid").compare(prefix), -1);

// utf16le, which es-module-lexer carries module text in.
eq("utf16le round trip", Buffer.from("abc", "utf16le").toString("utf16le"), "abc");
eq("utf16le bytes", Buffer.from("ab", "utf16le").length, 4);

if (failed) {
  console.log("crypto: " + failed + " FAILED");
  process.exit(1);
}
console.log("crypto: all checks passed");
