// A Chrome DevTools Protocol client built by hand over `net`, because Node
// ships no WebSocket client. It drives one `aetox-rt --inspect-brk run` job and
// prints one PASS/FAIL line per thing that has to work.
//
//   node fixtures/inspector/cdp.mjs
//
// The runtime's JSON event lines are read with `--json` (decision D1: a
// program's stdout is raw bytes unless the flag asks for the event stream).
//
// CDP_PORT selects the port (default 9229), CDP_HOLD_MS keeps the program
// stopped at the breakpoint that long before resuming — long enough to curl
// /json/list while it is paused.

import net from "node:net";
import http from "node:http";
import crypto from "node:crypto";
import path from "node:path";
import fs from "node:fs";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
// The runtime under test. The default is the Windows build this fixture was
// written beside. AETOX_BIN lets the caller drive the binary it just built,
// which is what verify/check.sh needs: it runs on Linux, where a .exe is a
// separate process on a separate loopback and cannot be reached from here.
const BIN = process.env.AETOX_BIN || path.join(ROOT, "bin", "aetox-rt.exe");
const TARGET_REL = path.join("fixtures", "inspector", "target.mjs");
const TARGET_ABS = path.join(ROOT, TARGET_REL);
const PORT = Number(process.env.CDP_PORT || 9229);
const HOLD_MS = Number(process.env.CDP_HOLD_MS || 0);

let pass = 0;
let fail = 0;

function check(name, ok, detail) {
  if (ok) {
    pass += 1;
  } else {
    fail += 1;
  }
  console.log(
    `${ok ? "PASS" : "FAIL"} ${name}${detail === undefined ? "" : ` — ${detail}`}`,
  );
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

// ---- HTTP ----------------------------------------------------------------

function getJson(url) {
  return new Promise((resolve, reject) => {
    const req = http.get(url, { timeout: 5000 }, (res) => {
      let body = "";
      res.setEncoding("utf8");
      res.on("data", (d) => (body += d));
      res.on("end", () => {
        try {
          resolve(JSON.parse(body));
        } catch (e) {
          reject(new Error(`bad json from ${url}: ${body}`));
        }
      });
    });
    req.on("timeout", () => req.destroy(new Error(`timeout on ${url}`)));
    req.on("error", reject);
  });
}

async function waitForPort(port, ms) {
  const deadline = Date.now() + ms;
  for (;;) {
    const open = await new Promise((resolve) => {
      const s = net.connect(port, "127.0.0.1");
      s.once("connect", () => {
        s.destroy();
        resolve(true);
      });
      s.once("error", () => resolve(false));
    });
    if (open) return true;
    if (Date.now() > deadline) return false;
    await sleep(25);
  }
}

function refused(port) {
  return new Promise((resolve) => {
    const s = net.connect(port, "127.0.0.1");
    s.once("connect", () => {
      s.destroy();
      resolve(null);
    });
    s.once("error", (e) => resolve(e.code || e.message));
  });
}

// ---- WebSocket (RFC 6455, client side) ------------------------------------

function masked(text) {
  const payload = Buffer.from(text, "utf8");
  const n = payload.length;
  let head;
  if (n < 126) {
    head = Buffer.alloc(2);
    head[1] = 0x80 | n;
  } else if (n < 65536) {
    head = Buffer.alloc(4);
    head[1] = 0x80 | 126;
    head.writeUInt16BE(n, 2);
  } else {
    head = Buffer.alloc(10);
    head[1] = 0x80 | 127;
    head.writeBigUInt64BE(BigInt(n), 2);
  }
  head[0] = 0x81;
  const mask = crypto.randomBytes(4);
  const body = Buffer.alloc(n);
  for (let i = 0; i < n; i += 1) body[i] = payload[i] ^ mask[i & 3];
  return Buffer.concat([head, mask, body]);
}

class Ws {
  constructor(socket) {
    this.sock = socket;
    this.buf = Buffer.alloc(0);
    this.events = [];
    this.scripts = new Map();
    this.pending = new Map();
    this.nextId = 1;
    this.closed = false;
    socket.on("data", (d) => {
      this.buf = Buffer.concat([this.buf, d]);
      this.drain();
    });
    socket.on("close", () => (this.closed = true));
    socket.on("error", () => (this.closed = true));
  }

  static connect(url) {
    const u = new URL(url);
    const key = crypto.randomBytes(16).toString("base64");
    const socket = net.connect(Number(u.port || 80), u.hostname);
    return new Promise((resolve, reject) => {
      let handshake = Buffer.alloc(0);
      const onData = (d) => {
        handshake = Buffer.concat([handshake, d]);
        const end = handshake.indexOf("\r\n\r\n");
        if (end < 0) return;
        const head = handshake.slice(0, end).toString("latin1");
        if (!/^HTTP\/1\.1 101/.test(head)) {
          reject(new Error(`handshake refused: ${head.split("\r\n")[0]}`));
          return;
        }
        socket.removeListener("data", onData);
        const ws = new Ws(socket);
        const rest = handshake.slice(end + 4);
        if (rest.length) {
          ws.buf = Buffer.concat([ws.buf, rest]);
          ws.drain();
        }
        resolve(ws);
      };
      socket.on("data", onData);
      socket.once("error", reject);
      socket.write(
        `GET ${u.pathname} HTTP/1.1\r\n` +
          `Host: ${u.host}\r\n` +
          "Upgrade: websocket\r\n" +
          "Connection: Upgrade\r\n" +
          `Sec-WebSocket-Key: ${key}\r\n` +
          "Sec-WebSocket-Version: 13\r\n\r\n",
      );
    });
  }

  drain() {
    for (;;) {
      if (this.buf.length < 2) return;
      const b0 = this.buf[0];
      const b1 = this.buf[1];
      const opcode = b0 & 0x0f;
      let len = b1 & 0x7f;
      let off = 2;
      if (len === 126) {
        if (this.buf.length < 4) return;
        len = this.buf.readUInt16BE(2);
        off = 4;
      } else if (len === 127) {
        if (this.buf.length < 10) return;
        len = Number(this.buf.readBigUInt64BE(2));
        off = 10;
      }
      if (b1 & 0x80) off += 4; // a server frame is never masked, but do not hang if it is
      if (this.buf.length < off + len) return;
      const payload = this.buf.slice(off, off + len);
      this.buf = this.buf.slice(off + len);
      if (opcode === 0x8) {
        this.closed = true;
        return;
      }
      if (opcode !== 0x1) continue;
      if (process.env.CDP_DEBUG) console.error("<<", payload.toString("utf8"));
      let msg;
      try {
        msg = JSON.parse(payload.toString("utf8"));
      } catch {
        continue;
      }
      if (msg.id !== undefined && this.pending.has(msg.id)) {
        const r = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        r(msg);
      } else {
        // A call frame names its script by id only, so keep the id → url map
        // as the messages arrive; `expect` consumes events out of the queue.
        if (msg.method === "Debugger.scriptParsed") {
          this.scripts.set(msg.params.scriptId, msg.params.url);
        }
        this.events.push(msg);
      }
    }
  }

  send(obj) {
    this.sock.write(masked(JSON.stringify(obj)));
  }

  call(method, params, timeout = 10000) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`no response to ${method}`));
      }, timeout);
      this.pending.set(id, (m) => {
        clearTimeout(timer);
        resolve(m);
      });
      this.send({ id, method, params: params || {} });
    });
  }

  async expect(pred, what, timeout = 10000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      const i = this.events.findIndex(pred);
      if (i >= 0) return this.events.splice(i, 1)[0];
      await sleep(10);
    }
    throw new Error(`timed out waiting for ${what}`);
  }
}

// ---- the checks -----------------------------------------------------------

/// A call frame names its script by id; the url comes from `scriptParsed`.
function scriptUrl(ws, scriptId) {
  return ws.scripts.get(scriptId);
}

/// The lines the program itself printed, out of the runtime's event stream.
function programOutput(out) {
  return out
    .split(/\r?\n/)
    .filter(Boolean)
    .map((l) => {
      try {
        return JSON.parse(l);
      } catch {
        return {};
      }
    })
    .filter((l) => l.ev === "out")
    .map((l) => l.text);
}

function breakLine() {
  const src = fs.readFileSync(TARGET_ABS, "utf8").split(/\r?\n/);
  const i = src.findIndex((l) => l.includes("cdp:breakpoint"));
  if (i < 0) throw new Error("target.mjs has no `cdp:breakpoint` marker");
  return i; // CDP lines are 0-based
}

function waitExit(proc, ms) {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve({ code: null, timedOut: true }), ms);
    proc.once("exit", (code) => {
      clearTimeout(timer);
      resolve({ code, timedOut: false });
    });
  });
}

async function withoutInspect() {
  const proc = spawn(BIN, ["run", "--json", TARGET_REL], { cwd: ROOT });
  let out = "";
  proc.stdout.setEncoding("utf8");
  proc.stdout.on("data", (d) => (out += d));
  const done = await waitExit(proc, 20000);
  const code = await refused(PORT);
  check(
    "5 without --inspect nothing listens on 9229",
    code === "ECONNREFUSED",
    `connect answered ${code}; run exited ${done.code}`,
  );
  return out;
}

async function inspected() {
  const proc = spawn(BIN, [`--inspect-brk=127.0.0.1:${PORT}`, "run", "--json", TARGET_REL], {
    cwd: ROOT,
  });
  let out = "";
  let err = "";
  proc.stdout.setEncoding("utf8");
  proc.stderr.setEncoding("utf8");
  proc.stdout.on("data", (d) => (out += d));
  proc.stderr.on("data", (d) => (err += d));

  if (!(await waitForPort(PORT, 15000))) {
    check("0 the inspector listens", false, `stderr: ${err.trim()}`);
    proc.kill();
    return;
  }

  // 1 — the target list.
  const list = await getJson(`http://127.0.0.1:${PORT}/json/list`);
  const t = Array.isArray(list) && list.length === 1 ? list[0] : null;
  check(
    "1 /json/list has exactly 1 target with a webSocketDebuggerUrl",
    !!t && typeof t.webSocketDebuggerUrl === "string" && t.webSocketDebuggerUrl.startsWith("ws://"),
    JSON.stringify(list),
  );
  if (!t) {
    proc.kill();
    return;
  }

  const ws = await Ws.connect(t.webSocketDebuggerUrl);
  await ws.call("Debugger.enable");

  // --inspect-brk: the program is stopped on its first line, before anything
  // it would print.
  const parsed = await ws.expect(
    (m) => m.method === "Debugger.scriptParsed" && String(m.params.url).endsWith("target.mjs"),
    "scriptParsed for target.mjs",
  );
  const url = parsed.params.url;
  const start = await ws.expect((m) => m.method === "Debugger.paused", "the start break");
  const top = start.params.callFrames[0];
  const topUrl = top && scriptUrl(ws, top.location.scriptId);
  check(
    "--inspect-brk stops before the first line of the target",
    programOutput(out).length === 0 && topUrl === url && top.location.lineNumber >= 0,
    `nothing printed yet, stopped at ${topUrl}:${top.location.lineNumber} (reason ${start.params.reason})`,
  );

  // 2 — evaluate.
  const ev = await ws.call("Runtime.evaluate", { expression: "6*7", returnByValue: true });
  const value = ev.result && ev.result.result && ev.result.result.value;
  check("2 Runtime.evaluate 6*7 returns 42", value === 42, `result.value = ${JSON.stringify(value)}`);

  // 3 — the profiler, started while stopped and stopped on a later break, so
  // the samples are of JavaScript that actually ran.
  await ws.call("Profiler.enable");
  await ws.call("Profiler.start");

  // 4 — a breakpoint by url on the marked line, then paused, then resume.
  const line = breakLine();
  const bp = await ws.call("Debugger.setBreakpointByUrl", {
    url,
    lineNumber: line,
    columnNumber: 0,
  });
  const bpOk = bp.result && Array.isArray(bp.result.locations) && bp.result.locations.length > 0;
  check("4a setBreakpointByUrl resolves to a location", bpOk, JSON.stringify(bp));

  await ws.call("Debugger.resume");
  const hit = await ws.expect((m) => m.method === "Debugger.paused", "the breakpoint");
  const frame = hit.params.callFrames[0];
  const hitUrl = scriptUrl(ws, frame.location.scriptId);
  check(
    "4b Debugger.paused arrives on the breakpoint line",
    hitUrl === url && frame.location.lineNumber === line,
    `paused at ${hitUrl}:${frame.location.lineNumber}, wanted ${url}:${line}`,
  );

  if (HOLD_MS > 0) {
    console.log(`holding the program paused for ${HOLD_MS} ms`);
    await sleep(HOLD_MS);
  }

  // The breakpoint has done its job. Left set, the second call to `add` would
  // stop the program again with nobody left to resume it.
  await ws.call("Debugger.removeBreakpoint", { breakpointId: bp.result.breakpointId });

  // 3 — stop the profiler while the program is stopped, then check the profile.
  const prof = await ws.call("Profiler.stop");
  const profile = prof.result && prof.result.profile;
  const nodes = profile && profile.nodes;
  check(
    "3 Profiler.stop returns a profile with nodes",
    Array.isArray(nodes) && nodes.length > 0,
    `${Array.isArray(nodes) ? nodes.length : 0} nodes, ` +
      `${profile && profile.samples ? profile.samples.length : 0} samples, ` +
      `functions ${JSON.stringify((nodes || []).map((n) => n.callFrame.functionName).filter(Boolean).slice(0, 6))}`,
  );

  await ws.call("Debugger.resume");
  const done = await waitExit(proc, 20000);
  const lines = out
    .split(/\r?\n/)
    .filter(Boolean)
    .map((l) => {
      try {
        return JSON.parse(l);
      } catch {
        return { ev: "?", text: l };
      }
    });
  const texts = lines.filter((l) => l.ev === "out").map((l) => l.text);
  const okOut =
    texts.includes("first=5") && texts.includes("second=42") && texts.includes("target done");
  check(
    "4c after resume the program prints its own output and exits 0",
    okOut && done.code === 0 && !done.timedOut,
    `exit ${done.code}, stdout ${JSON.stringify(texts)}`,
  );
  ws.sock.destroy();
}

async function main() {
  await withoutInspect();
  await inspected();
  console.log(`\n${pass} passed, ${fail} failed`);
  process.exit(fail === 0 ? 0 : 1);
}

main().catch((e) => {
  console.log(`FAIL client error — ${e && e.stack ? e.stack : e}`);
  process.exit(1);
});
