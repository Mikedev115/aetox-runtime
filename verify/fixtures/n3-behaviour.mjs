// N3 evidence: the same file on node and on aetox-rt, one `check=` line per
// behaviour. The two outputs must be byte-identical; `node` supplies the
// answer, this runtime has to supply the same one.
//
//   node verify/fixtures/n3-behaviour.mjs               > node.txt
//   bin/aetox-rt.exe run -A verify/fixtures/n3-behaviour.mjs  > aetox.txt
//   diff node.txt aetox.txt
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const lines = [];
function check(name, fn) {
  let value;
  try {
    value = fn();
  } catch (e) {
    value = "THROWS " + ((e && e.code) || "") + " " + String((e && e.message) || e).split("\n")[0];
  }
  lines.push("check=" + name + " " + JSON.stringify(value));
}

// ---- async_hooks ---------------------------------------------------------
check("async_hooks.asyncWrapProviders", () => {
  const p = require("node:async_hooks").asyncWrapProviders;
  return { NONE: p.NONE, PROMISE: p.PROMISE, TLSWRAP: p.TLSWRAP, keys: Object.keys(p).length };
});

// ---- buffer --------------------------------------------------------------
check("buffer.File", () => require("node:buffer").File === File);
check("buffer.resolveObjectURL round trip", () => {
  const b = require("node:buffer");
  const blob = new Blob(["hello"]);
  const id = URL.createObjectURL(blob);
  const back = b.resolveObjectURL(id);
  const isBlob = back instanceof Blob;
  URL.revokeObjectURL(id);
  return { prefix: String(id).slice(0, 13), isBlob, revoked: b.resolveObjectURL(id) === undefined };
});
check("buffer.resolveObjectURL unknown", () => require("node:buffer").resolveObjectURL("blob:nodedata:none"));

// ---- http ----------------------------------------------------------------
check("http.CloseEvent", () => {
  const C = require("node:http").CloseEvent;
  const e = new C("close", { wasClean: true, code: 1000, reason: "bye" });
  return { type: e.type, wasClean: e.wasClean, code: e.code, reason: e.reason, isEvent: e instanceof Event };
});
check("http.MessageEvent", () => {
  const M = require("node:http").MessageEvent;
  const e = new M("message", { data: "x", origin: "o", lastEventId: "7" });
  return { type: e.type, data: e.data, origin: e.origin, lastEventId: e.lastEventId, isEvent: e instanceof Event };
});

// ---- net -----------------------------------------------------------------
check("net._normalizeArgs", () => {
  const n = require("node:net");
  const shape = (args) => {
    const r = n._normalizeArgs(args);
    return {
      isArray: Array.isArray(r),
      len: r.length,
      port: r[0].port === undefined ? null : r[0].port,
      host: r[0].host === undefined ? null : r[0].host,
      cb: typeof r[1],
    };
  };
  return [shape([]), shape(["8000"]), shape(["8000", "localhost"]), shape([8000, () => {}]), shape([{ port: 8000 }])];
});
check("net._setSimultaneousAccepts", () => String(require("node:net")._setSimultaneousAccepts()));

// ---- timers --------------------------------------------------------------
check("timers enroll/active/unenroll", () => {
  const timers = require("node:timers");
  const t = setTimeout(() => {}, 100000);
  const out = {};
  out.active = String(timers.active(t));
  out.enroll = String(timers.enroll(t, 5000));
  out.idleAfterEnroll = t._idleTimeout;
  out.unenroll = String(timers.unenroll(t));
  out.idleAfterUnenroll = t._idleTimeout;
  out.unrefActive = String(timers._unrefActive(t));
  out.hasRef = typeof t.hasRef === "function" ? t.hasRef() : "no-hasRef";
  clearTimeout(t);
  return out;
});

// ---- tls -----------------------------------------------------------------
check("tls CA lists", () => {
  const tls = require("node:tls");
  const kind = (k) => Array.isArray(tls.getCACertificates(k));
  const before = tls.getCACertificates("default").length;
  tls.setDefaultCACertificates([]);
  const emptied = tls.getCACertificates("default").length;
  tls.setDefaultCACertificates(tls.rootCertificates);
  const restored = tls.getCACertificates("default").length === tls.rootCertificates.length;
  return { default: kind("default"), bundled: kind("bundled"), system: kind("system"), emptied, restored, beforeKind: typeof before };
});
check("tls.getCACertificates bad type", () => require("node:tls").getCACertificates("nope"));

// ---- stream --------------------------------------------------------------
await new Promise((done) => {
  const { compose, Transform } = require("node:stream");
  const up = new Transform({ transform(c, e, cb) { cb(null, String(c).toUpperCase()); } });
  const ex = new Transform({ transform(c, e, cb) { cb(null, String(c) + "!"); } });
  const both = compose(up, ex);
  let got = "";
  both.on("data", (c) => { got += String(c); });
  both.on("end", () => { lines.push('check=stream.compose ' + JSON.stringify({ out: got })); done(); });
  both.write("hi");
  both.end();
});

// ---- perf_hooks ----------------------------------------------------------
check("perf_hooks.createHistogram", () => {
  const h = require("node:perf_hooks").createHistogram({ lowest: 1, highest: 1000, figures: 2 });
  h.record(5);
  h.record(5);
  const out = { count: h.count, min: h.min, max: h.max, mean: h.mean, p50: h.percentile(50), stddev: h.stddev };
  out.recordHigh = (() => { try { h.record(5000); return "no-throw"; } catch (e) { return e.code; } })();
  out.badPercentile = (() => { try { h.percentile(101); return "no-throw"; } catch (e) { return e.code; } })();
  h.reset();
  out.afterReset = { count: h.count, max: h.max };
  return out;
});

// ---- vm ------------------------------------------------------------------
check("vm.createScript", () => {
  const vm = require("node:vm");
  const s = vm.createScript("1 + 1");
  return { ctor: s.constructor.name, ran: s.runInThisContext(), hasCachedData: typeof s.cachedData };
});

// ---- v8 ------------------------------------------------------------------
check("v8.isStringOneByteRepresentation", () => {
  const v8 = require("node:v8");
  return { ascii: v8.isStringOneByteRepresentation("abc"), thai: v8.isStringOneByteRepresentation("\u0e01") };
});
check("v8.getCppHeapStatistics", () => {
  const s = require("node:v8").getCppHeapStatistics();
  return {
    keys: Object.keys(s).sort(),
    committed: s.committed_size_bytes,
    spaces: s.space_statistics.map((x) => x.name),
    detail: s.detail_level,
  };
});

// ---- worker_threads ------------------------------------------------------
// awaited here rather than inside check(): a promise pushed through
// JSON.stringify is `{}`, which would compare equal while checking nothing.
{
  const wt = require("node:worker_threads");
  let result;
  try {
    const own = await wt.postMessageToThread(wt.threadId, { a: 1 }).then(() => "resolved", (e) => e.code);
    const other = await wt.postMessageToThread(987654, { a: 1 }).then(() => "resolved", (e) => e.code);
    result = { own, other };
  } catch (e) {
    result = "THROWS " + String((e && e.message) || e).split("\n")[0];
  }
  lines.push("check=worker_threads.postMessageToThread " + JSON.stringify(result));
}

for (const l of lines) console.log(l);
