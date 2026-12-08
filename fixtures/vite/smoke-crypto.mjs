import crypto from "node:crypto";
console.log("getHashes", JSON.stringify(crypto.getHashes()));
for (const a of ["md5", "sha1", "sha256", "sha384", "sha512", "sha512-256"]) {
  console.log(a, crypto.createHash(a).update("abc").digest("hex"));
}
console.log("one-shot", crypto.hash("sha256", "hello", "hex"));
console.log("empty md5", crypto.createHash("md5").digest("hex"));
console.log("utf8", crypto.createHash("sha256").update("héllo").digest("hex"));
const h = crypto.createHash("sha256").update("a");
const c = h.copy();
console.log("copy", h.update("b").digest("hex"), c.update("c").digest("hex"));
try { crypto.createHash("nope"); } catch (e) { console.log("throws", e.code, e.message); }
