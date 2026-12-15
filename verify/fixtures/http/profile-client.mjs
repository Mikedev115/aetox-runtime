// Drives the runtime's CDP inspector from system node to capture a V8 CPU
// profile of the node:http hello fixture under load.
//
//   node verify/fixtures/http/profile-client.mjs <cdpPort> <httpPort> [seconds] [outPath]
//
// Connects to http://127.0.0.1:<cdpPort>/json/list, enables and starts the
// Profiler, runs .aetox-rt/bench/load.exe against the server, stops the
// Profiler, writes the .cpuprofile, and prints the top 15 self-time frames.

import net from "node:net";
import http from "node:http";
import crypto from "node:crypto";
import path from "node:path";
import fs from "node:fs";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const LOAD_EXE = path.join(ROOT, ".aetox-rt", "bench", "load.exe");

const [cdpPortArg, httpPortArg, secondsArg, outArg] = process.argv.slice(2);
if (!cdpPortArg || !httpPortArg) {
  console.error("usage: node profile-client.mjs <cdpPort> <httpPort> [seconds] [outPath]");
  process.exit(2);
}
const CDP_PORT = Number(cdpPortArg);
const HTTP_PORT = Number(httpPortArg);
const SECONDS = Number(secondsArg || 5);
const OUT_PATH = outArg
  ? path.resolve(process.cwd(), outArg)
  : path.join(ROOT, ".aetox-rt", "bench", "http.cpuprofile");

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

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
      if (b1 & 0x80) off += 4;
      if (this.buf.length < off + len) return;
      const payload = this.buf.slice(off, off + len);
      this.buf = this.buf.slice(off + len);
      if (opcode === 0x8) {
        this.closed = true;
        return;
      }
      if (opcode === 0x9) {
        // ping -> pong (unmasked, client-to-server frames would need masking,
        // but the server does not ping here; just ignore)
        continue;
      }
      if (opcode !== 0x1) continue;
      let msg;
      try {
        msg = JSON.parse(payload.toString("utf8"));
      } catch {
        continue;
      }
      // Match responses by id; ignore events and anything else.
      if (msg.id !== undefined && this.pending.has(msg.id)) {
        const r = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        r(msg);
      }
    }
  }

  send(obj) {
    this.sock.write(masked(JSON.stringify(obj)));
  }

  call(method, params, timeout = 30000) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`no response to ${method}`));
      }, timeout);
      this.pending.set(id, (m) => {
        clearTimeout(timer);
        if (m.error) {
          reject(new Error(`${method} failed: ${JSON.stringify(m.error)}`));
        } else {
          resolve(m);
        }
      });
      this.send({ id, method, params: params || {} });
    });
  }
}

function runLoad() {
  return new Promise((resolve, reject) => {
    if (!fs.existsSync(LOAD_EXE)) {
      reject(new Error(`load generator missing: ${LOAD_EXE}`));
      return;
    }
    const proc = spawn(
      LOAD_EXE,
      [`http://127.0.0.1:${HTTP_PORT}/`, "50", `${SECONDS}s`],
      { cwd: ROOT, stdio: ["ignore", "pipe", "pipe"] },
    );
    let out = "";
    let err = "";
    proc.stdout.setEncoding("utf8");
    proc.stderr.setEncoding("utf8");
    proc.stdout.on("data", (d) => (out += d));
    proc.stderr.on("data", (d) => (err += d));
    proc.once("error", reject);
    proc.once("exit", (code, signal) => {
      resolve({ code, signal, out: out.trim(), err: err.trim() });
    });
  });
}

function report(profile) {
  const nodes = Array.isArray(profile.nodes) ? profile.nodes : [];
  const byId = new Map();
  for (const n of nodes) byId.set(n.id, n);

  const samples = Array.isArray(profile.samples) ? profile.samples : null;
  let total = 0;
  // Self time per callFrame aggregated across tree nodes.
  const selfByFrame = new Map();
  const frameKey = (cf) => `${cf.functionName}\u0000${cf.url}\u0000${cf.lineNumber}\u0000${cf.columnNumber}`;

  if (samples && samples.length > 0) {
    total = samples.length;
    for (const id of samples) {
      const n = byId.get(id);
      if (!n) continue;
      const k = frameKey(n.callFrame);
      selfByFrame.set(k, (selfByFrame.get(k) || 0) + 1);
    }
  } else {
    for (const n of nodes) {
      const h = n.hitCount || 0;
      total += h;
      if (h > 0) {
        const k = frameKey(n.callFrame);
        selfByFrame.set(k, (selfByFrame.get(k) || 0) + h);
      }
    }
  }

  const rows = [...selfByFrame.entries()]
    .map(([k, count]) => {
      const [functionName, url, lineNumber] = k.split("\u0000");
      return { functionName, url, lineNumber: Number(lineNumber), count };
    })
    .sort((a, b) => b.count - a.count);

  console.log(`TOTAL_SAMPLES ${total}`);
  const top = rows.slice(0, 15);
  let topSum = 0;
  for (const r of top) {
    topSum += r.count;
    const pct = total > 0 ? (r.count / total) * 100 : 0;
    const url = r.url || "(native)";
    const line = r.lineNumber + 1;
    console.log(`  ${pct.toFixed(1)}%  ${r.functionName || "(anonymous)"}  ${url}:${line}`);
  }
  const share = total > 0 ? (topSum / total) * 100 : 0;
  console.log(`TOP15_SHARE ${share.toFixed(1)}%`);
}

async function main() {
  const list = await getJson(`http://127.0.0.1:${CDP_PORT}/json/list`);
  const target = Array.isArray(list) ? list.find((t) => t && t.webSocketDebuggerUrl) : null;
  if (!target) {
    throw new Error(`no CDP target with webSocketDebuggerUrl in /json/list: ${JSON.stringify(list)}`);
  }
  const ws = await Ws.connect(target.webSocketDebuggerUrl);
  try {
    await ws.call("Profiler.enable"); // id 1
    await ws.call("Profiler.start"); // id 2
    const load = await runLoad();
    if (load.out) console.log(load.out);
    if (load.err) console.error(load.err);
    if (load.code !== 0) {
      throw new Error(`load generator exited ${load.code} (signal ${load.signal})`);
    }
    const stopped = await ws.call("Profiler.stop", undefined, 60000); // id 3
    const profile = stopped.result && stopped.result.profile;
    if (!profile) {
      throw new Error(`Profiler.stop returned no profile: ${JSON.stringify(stopped)}`);
    }
    fs.mkdirSync(path.dirname(OUT_PATH), { recursive: true });
    fs.writeFileSync(OUT_PATH, JSON.stringify(profile));
    console.log(`PROFILE ${OUT_PATH} ${fs.statSync(OUT_PATH).size} bytes`);
    report(profile);
  } finally {
    ws.sock.destroy();
    ws.closed = true;
  }
}

main().catch((e) => {
  console.error(`FAIL ${e && e.stack ? e.stack : e}`);
  process.exit(1);
});
