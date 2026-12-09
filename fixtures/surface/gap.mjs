// The names `surface-gap.js` adds, called rather than counted: a name that
// exists and answers wrongly is worse than an absent one, and this prints the
// answer so `node` and `aetox-rt` can be diffed line for line.
//
//   node fixtures/surface/gap.mjs
//   bin/aetox-rt.exe run --allow-fs=. --allow-env=* fixtures/surface/gap.mjs
// `require`, not `import`: the ESM wrapper of each builtin names its exports
// in a fixed list (`rust/src/module.rs`), so a name added to the module object
// is reachable through `require` first. The ESM lists are a separate gap and
// are reported as one.
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const querystring = require("node:querystring");
const cluster = require("node:cluster");
const buffer = require("node:buffer");
const B = buffer.Buffer;
const events = require("node:events");
const http = require("node:http");
const stream = require("node:stream");
const tls = require("node:tls");
const net = require("node:net");
const assert = require("node:assert");
const perf_hooks = require("node:perf_hooks");
const worker_threads = require("node:worker_threads");
const os = require("node:os");
const readline = require("node:readline");

const say = (k, v) => console.log(k + ": " + v);
const tmp = path.join(process.cwd(), ".aetox-rt", "surface-gap");
fs.rmSync(tmp, { recursive: true, force: true });
fs.mkdirSync(tmp, { recursive: true });
fs.writeFileSync(path.join(tmp, "a.txt"), "hello");
fs.writeFileSync(path.join(tmp, "b.txt"), "world");
fs.mkdirSync(path.join(tmp, "sub"));
fs.writeFileSync(path.join(tmp, "sub", "c.txt"), "deep");

say("fs.F_OK,R_OK,W_OK,X_OK", [fs.F_OK, fs.R_OK, fs.W_OK, fs.X_OK].join(","));
say("fs._toUnixTimestamp(Date)", fs._toUnixTimestamp(new Date(946659600000)));
say("fs._toUnixTimestamp(number)", fs._toUnixTimestamp(946659600));
say("fs.SlowBuffer type", typeof fs.SlowBuffer);
const rs = fs.createReadStream(path.join(tmp, "a.txt"));
say("read stream is fs.ReadStream", rs instanceof fs.ReadStream);
say("FileReadStream is ReadStream", fs.FileReadStream === fs.ReadStream);
rs.destroy();

const dir = fs.opendirSync(tmp);
const names = [];
for (let d = dir.readSync(); d !== null; d = dir.readSync()) names.push(d.name + (d.isDirectory() ? "/" : ""));
say("Dir iteration", names.sort().join(","));
say("Dir is fs.Dir", dir instanceof fs.Dir);

say("globSync *.txt", fs.globSync(path.join(tmp, "*.txt")).map((p) => path.basename(p)).join(","));
say("globSync **/*.txt", fs.globSync(path.join(tmp, "**", "*.txt")).map((p) => path.basename(p)).sort().join(","));
const globbed = [];
for await (const p of fs.promises.glob(path.join(tmp, "*.txt"))) globbed.push(path.basename(p));
say("glob async", globbed.sort().join(","));
const viaCb = await new Promise((resolve, reject) => {
  fs.glob(path.join(tmp, "*.txt"), (err, it) => (err ? reject(err) : resolve(it)));
});
const cbNames = [];
for await (const p of viaCb) cbNames.push(path.basename(p));
say("glob callback", cbNames.sort().join(","));

const blob = await fs.openAsBlob(path.join(tmp, "a.txt"), { type: "text/plain" });
say("openAsBlob", (await blob.text()) + "/" + blob.type);

const fd = fs.openSync(path.join(tmp, "b.txt"), "r+");
fs.fdatasyncSync(fd);
fs.fchmodSync(fd, 0o644);
fs.fchownSync(fd, 0, 0);
fs.ftruncateSync(fd, 3);
fs.closeSync(fd);
say("ftruncate through fd", fs.readFileSync(path.join(tmp, "b.txt"), "utf8"));
say("fs.fdatasync/fsync are functions", [typeof fs.fdatasync, typeof fs.fsync, typeof fs.ftruncate].join(","));
say("fs.promises.glob type", typeof fs.promises.glob);

say("querystring.encode", querystring.encode({ a: 1, b: "x y" }));
say("querystring.decode", JSON.stringify(querystring.decode("a=1&b=x%20y")));
const un = querystring.unescapeBuffer("a%20b+c");
say("unescapeBuffer", un.constructor.name + ":" + B.from(un).toString());

const fileUrl = url.pathToFileURL(path.join(tmp, "a.txt")).href;
say("fileURLToPathBuffer", Buffer.isBuffer(url.fileURLToPathBuffer(fileUrl)) + ":" + path.basename(url.fileURLToPathBuffer(fileUrl).toString()));
say("url.resolve", url.resolve("https://example.test/a/b", "../c?d=1"));
const ro = url.resolveObject("https://example.test/a/b", "../c?d=1");
say("resolveObject", [ro.href, ro.pathname, ro.query, ro.slashes].join("|"));

say("path.matchesGlob **/*.js", path.matchesGlob("a/b.js", "**/*.js"));
say("path.matchesGlob *.js", path.matchesGlob("a/b.js", "*.js"));
say("path._makeLong is absolute", path.isAbsolute(path._makeLong("x/y")));

say("cluster", [cluster.SCHED_NONE, cluster.SCHED_RR, cluster.schedulingPolicy].join(","));
say("buffer.INSPECT_MAX_BYTES", buffer.INSPECT_MAX_BYTES);
say("buffer.Blob is global", buffer.Blob === globalThis.Blob);
say("buffer.SlowBuffer(4).length", buffer.SlowBuffer(4).length);

const EEAR = new events.EventEmitterAsyncResource({ name: "probe" });
let heard = null;
EEAR.on("x", (v) => {
  heard = v;
});
EEAR.emit("x", 42);
say("EventEmitterAsyncResource", heard + "/" + typeof EEAR.asyncId);
say("http.WebSocket is global", http.WebSocket === globalThis.WebSocket);

const [sa, sb] = stream.duplexPair();
sa.write("through");
const got = await new Promise((resolve) => sb.once("data", (c) => resolve(String(c))));
say("stream.duplexPair", got);
say("stream._uint8ArrayToBuffer", stream._uint8ArrayToBuffer(new Uint8Array([1, 2])).constructor.name);
say("stream.isDestroyed/isDisturbed/isErrored", [stream.isDestroyed(sa), stream.isDisturbed(sa), stream.isErrored(sa)].join(","));

say("tls.DEFAULT_ECDH_CURVE", tls.DEFAULT_ECDH_CURVE);
const alpn = {};
tls.convertALPNProtocols(["h2", "http/1.1"], alpn);
say("tls.convertALPNProtocols head", alpn.ALPNProtocols.slice(0, 4).join(","));
say("tls.DEFAULT_CIPHERS has TLS_AES", tls.DEFAULT_CIPHERS.indexOf("TLS_AES") >= 0);

const addr = new net.SocketAddress({ address: "127.0.0.1", port: 80 });
say("net.SocketAddress", JSON.stringify(addr.toJSON()));
say("net.SocketAddress.parse", JSON.stringify(net.SocketAddress.parse("[::1]:443").toJSON()));
say("net.autoSelectFamily", [net.getDefaultAutoSelectFamily(), net.getDefaultAutoSelectFamilyAttemptTimeout()].join(","));
net.setDefaultAutoSelectFamily(false);
net.setDefaultAutoSelectFamilyAttemptTimeout(500);
say("net after set", [net.getDefaultAutoSelectFamily(), net.getDefaultAutoSelectFamilyAttemptTimeout()].join(","));

try {
  assert.notDeepEqual({ a: 1 }, { a: 2 });
  say("notDeepEqual passes on different", "ok");
} catch (e) {
  say("notDeepEqual passes on different", "FAILED " + e.code);
}
try {
  assert.notDeepEqual({ a: 1 }, { a: 1 });
  say("notDeepEqual throws on equal", "FAILED");
} catch (e) {
  say("notDeepEqual throws on equal", e.code);
}
try {
  assert.doesNotMatch("abc", /z/);
  say("doesNotMatch", "ok");
} catch (e) {
  say("doesNotMatch", "FAILED " + e.code);
}
await assert.doesNotReject(async () => {});
say("doesNotReject resolves", "ok");
assert.partialDeepStrictEqual({ a: 1, b: { c: 2, d: 3 } }, { b: { c: 2 } });
say("partialDeepStrictEqual", "ok");
const tracker = new assert.CallTracker();
const tracked = tracker.calls(() => 1, 2);
tracked();
tracked();
tracker.verify();
say("CallTracker verify after exact calls", "ok");
say("assert.Assert type", typeof assert.Assert);

say("performance instanceof Performance", perf_hooks.performance instanceof perf_hooks.Performance);
say("PerformanceResourceTiming type", typeof perf_hooks.PerformanceResourceTiming);

say("worker threadName/isInternalThread", JSON.stringify([worker_threads.threadName, worker_threads.isInternalThread]));
say("os.getPriority/setPriority", [os.getPriority(), typeof os.setPriority].join(","));
os.setPriority(10);
say("os.setPriority(10)", "ok");
say("readline.promises", typeof readline.promises.createInterface);

fs.rmSync(tmp, { recursive: true, force: true });
