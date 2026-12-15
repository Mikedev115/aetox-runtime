// Raw-wire HTTP parity harness. Runs with the system node:
//
//   node verify/fixtures/http/parity.mjs <out.json> <port> <server command...>
//
// The command's `<port>` token is replaced with <port> (appended if absent).
// Spawns the server, waits for `LISTENING <port>` on stdout, sends the raw
// probes over node:net, and writes the normalized responses as JSON:
//   {probes: [{name, statusLine, headersOrdered, headersMap, bodyB64}]}
// The Date header value is normalized to <DATE>; chunked bodies are decoded.
import net from 'node:net';
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const argv = process.argv.slice(2);
if (argv.length < 3) {
  console.error('usage: node parity.mjs <out.json> <port> <server command...>');
  process.exit(2);
}
const outPath = argv[0];
const port = Number(argv[1]);
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  console.error('parity: invalid port ' + JSON.stringify(argv[1]));
  process.exit(2);
}
let cmd = argv.slice(2);
if (cmd.includes('<port>')) {
  cmd = cmd.map((a) => (a === '<port>' ? String(port) : a));
} else {
  cmd = cmd.concat([String(port)]);
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

function withTimeout(p, ms, label) {
  let timer;
  const t = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(label + ': timed out after ' + ms + 'ms')), ms);
  });
  return Promise.race([p, t]).finally(() => clearTimeout(timer));
}

function tryConnect(host, p) {
  return new Promise((resolve, reject) => {
    const s = net.connect({host, port: p});
    const done = (ok, err) => {
      s.removeAllListeners();
      s.on('error', () => {});
      s.destroy();
      if (ok) resolve(true);
      else reject(err || new Error('connect failed'));
    };
    s.once('connect', () => done(true));
    s.once('error', (e) => done(false, e));
    s.setTimeout(500, () => done(false, new Error('connect timeout')));
  });
}

async function startServer(args, p) {
  let stdout = '';
  let stderr = '';
  let exited = false;
  let exitCode = null;
  const child = spawn(args[0], args.slice(1), {
    cwd: process.cwd(),
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  });
  child.stdout.on('data', (d) => { stdout += d.toString('utf8'); });
  child.stderr.on('data', (d) => { stderr += d.toString('utf8'); });
  child.on('exit', (code, signal) => { exited = true; exitCode = code === null ? signal : code; });

  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    if (exited) {
      throw new Error('server exited before LISTENING (code=' + exitCode + ')\nstdout:\n' + stdout + '\nstderr:\n' + stderr);
    }
    if (/LISTENING\s+\d+/.test(stdout)) break;
    await sleep(25);
  }
  if (!/LISTENING\s+\d+/.test(stdout)) {
    try { child.kill(); } catch {}
    throw new Error('server did not print LISTENING within 30s\nstdout:\n' + stdout + '\nstderr:\n' + stderr);
  }
  const connectDeadline = Date.now() + 5000;
  let connected = false;
  while (Date.now() < connectDeadline) {
    try {
      connected = await tryConnect('127.0.0.1', p);
      if (connected) break;
    } catch {}
    if (exited) {
      throw new Error('server exited before accepting connections (code=' + exitCode + ')\nstdout:\n' + stdout + '\nstderr:\n' + stderr);
    }
    await sleep(25);
  }
  if (!connected) {
    try { child.kill(); } catch {}
    throw new Error('server never accepted a connection on ' + p + '\nstdout:\n' + stdout + '\nstderr:\n' + stderr);
  }
  return child;
}

async function stopServer(child) {
  if (!child || child.exitCode !== null) return;
  try { child.kill(); } catch {}
  const deadline = Date.now() + 2000;
  while (child.exitCode === null && Date.now() < deadline) await sleep(25);
  if (child.exitCode === null) {
    spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], {stdio: 'ignore', windowsHide: true});
  }
}

function tryParse(buf, isHead) {
  const headEnd = buf.indexOf('\r\n\r\n');
  if (headEnd < 0) return null;
  const headText = buf.subarray(0, headEnd).toString('latin1');
  const lines = headText.split('\r\n');
  const statusLine = lines[0];
  const headersOrdered = [];
  const headersMap = Object.create(null);
  for (let i = 1; i < lines.length; i++) {
    const line = lines[i];
    if (!line) continue;
    const ci = line.indexOf(':');
    if (ci < 0) continue;
    const name = line.slice(0, ci).trim();
    let value = line.slice(ci + 1).trim();
    if (name.toLowerCase() === 'date') value = '<DATE>';
    headersOrdered.push([name, value]);
    const k = name.toLowerCase();
    if (Object.prototype.hasOwnProperty.call(headersMap, k)) headersMap[k] = headersMap[k] + ', ' + value;
    else headersMap[k] = value;
  }
  const bodyStart = headEnd + 4;
  if (isHead) {
    return {statusLine, headersOrdered, headersMap, body: Buffer.alloc(0), rest: buf.subarray(bodyStart)};
  }
  const te = headersMap['transfer-encoding'];
  if (te && te.toLowerCase().includes('chunked')) {
    let pos = bodyStart;
    const parts = [];
    for (;;) {
      const nl = buf.indexOf('\r\n', pos);
      if (nl < 0) return null;
      const sizeLine = buf.subarray(pos, nl).toString('latin1');
      const semi = sizeLine.indexOf(';');
      const hex = (semi >= 0 ? sizeLine.slice(0, semi) : sizeLine).trim();
      if (!/^[0-9a-fA-F]+$/.test(hex)) throw new Error('bad chunk size line ' + JSON.stringify(sizeLine));
      const size = parseInt(hex, 16);
      pos = nl + 2;
      if (size === 0) {
        for (;;) {
          const tnl = buf.indexOf('\r\n', pos);
          if (tnl < 0) return null;
          const tline = buf.subarray(pos, tnl).toString('latin1');
          pos = tnl + 2;
          if (tline === '') break;
        }
        const body = Buffer.concat(parts.map((b) => Buffer.from(b)));
        return {statusLine, headersOrdered, headersMap, body, rest: buf.subarray(pos)};
      }
      if (buf.length < pos + size + 2) return null;
      if (buf[pos + size] !== 13 || buf[pos + size + 1] !== 10) throw new Error('bad chunk terminator');
      parts.push(buf.subarray(pos, pos + size));
      pos += size + 2;
    }
  }
  if (headersMap['content-length'] !== undefined) {
    const n = parseInt(headersMap['content-length'], 10);
    if (!Number.isFinite(n) || n < 0) throw new Error('bad content-length ' + headersMap['content-length']);
    if (buf.length < bodyStart + n) return null;
    return {
      statusLine,
      headersOrdered,
      headersMap,
      body: buf.subarray(bodyStart, bodyStart + n),
      rest: buf.subarray(bodyStart + n),
    };
  }
  throw new Error('response has neither content-length nor chunked encoding: ' + statusLine);
}

class Conn {
  constructor(p) {
    this.buf = Buffer.alloc(0);
    this.closed = false;
    this.error = null;
    this.cbs = new Set();
    this.sock = net.connect({host: '127.0.0.1', port: p});
    this.readyPromise = new Promise((resolve, reject) => {
      this.sock.once('connect', resolve);
      this.sock.once('error', reject);
    });
    this.sock.on('data', (d) => {
      this.buf = Buffer.concat([this.buf, d]);
      this._kick();
    });
    this.sock.on('end', () => { this.closed = true; this._kick(); });
    this.sock.on('close', () => { this.closed = true; this._kick(); });
    this.sock.on('error', (e) => { this.error = e; this._kick(); });
  }
  ready() {
    return withTimeout(this.readyPromise, 5000, 'connect');
  }
  send(data) {
    this.sock.write(data);
  }
  response(isHead) {
    return withTimeout(new Promise((resolve, reject) => {
      let done = false;
      const check = () => {
        if (done) return;
        if (this.error) {
          done = true;
          this.cbs.delete(check);
          reject(this.error);
          return;
        }
        let r;
        try {
          r = tryParse(this.buf, isHead);
        } catch (e) {
          done = true;
          this.cbs.delete(check);
          reject(e);
          return;
        }
        if (r) {
          done = true;
          this.cbs.delete(check);
          this.buf = Buffer.from(r.rest);
          resolve(r);
          return;
        }
        if (this.closed) {
          done = true;
          this.cbs.delete(check);
          reject(new Error('connection closed with incomplete response; buffered=' + JSON.stringify(this.buf.toString('latin1').slice(0, 240))));
        }
      };
      this.cbs.add(check);
      check();
    }), 10000, 'response');
  }
  close() {
    try { this.sock.destroy(); } catch {}
  }
  async endAndWait() {
    try { this.sock.end(); } catch {}
    this.close();
  }
  _kick() {
    for (const cb of [...this.cbs]) cb();
  }
}

function makeProbe(name, r) {
  const headersMap = {};
  for (const k of Object.keys(r.headersMap)) headersMap[k] = r.headersMap[k];
  return {
    name,
    statusLine: r.statusLine,
    headersOrdered: r.headersOrdered,
    headersMap,
    bodyB64: Buffer.from(r.body).toString('base64'),
  };
}

async function oneShot(p, request, name, isHead) {
  const c = new Conn(p);
  try {
    await c.ready();
    c.send(request);
    const r = await c.response(!!isHead);
    return makeProbe(name, r);
  } finally {
    c.close();
  }
}

function hostHeader(p) {
  return '127.0.0.1:' + p;
}

async function main() {
  let server = null;
  const probes = [];
  try {
    server = await startServer(cmd, port);

    // 1 + 2: GET / and a second GET / on the SAME keep-alive socket.
    {
      const c = new Conn(port);
      try {
        await c.ready();
        c.send('GET / HTTP/1.1\r\nHost: ' + hostHeader(port) + '\r\nConnection: keep-alive\r\n\r\n');
        const r1 = await c.response(false);
        probes.push(makeProbe('get-root-1', r1));
        c.send('GET / HTTP/1.1\r\nHost: ' + hostHeader(port) + '\r\nConnection: close\r\n\r\n');
        const r2 = await c.response(false);
        probes.push(makeProbe('get-root-2-keepalive', r2));
      } finally {
        c.close();
      }
    }

    // 3: HEAD /
    probes.push(await oneShot(
      port,
      'HEAD / HTTP/1.1\r\nHost: ' + hostHeader(port) + '\r\nConnection: close\r\n\r\n',
      'head-root',
      true
    ));

    // 4: GET /custom with an X-Probe header.
    probes.push(await oneShot(
      port,
      'GET /custom HTTP/1.1\r\nHost: ' + hostHeader(port) + '\r\nX-Probe: parity\r\nConnection: close\r\n\r\n',
      'get-custom',
      false
    ));

    // 5: POST /echo with a UTF-8 body and Content-Length.
    {
      const body = Buffer.from('round trip: åäö 1234567890', 'utf8');
      const head =
        'POST /echo HTTP/1.1\r\n' +
        'Host: ' + hostHeader(port) + '\r\n' +
        'Content-Type: text/plain; charset=utf-8\r\n' +
        'Content-Length: ' + body.length + '\r\n' +
        'Connection: close\r\n\r\n';
      const req = Buffer.concat([Buffer.from(head, 'latin1'), body]);
      probes.push(await oneShot(port, req, 'post-echo', false));
    }

    // 6: GET /missing
    probes.push(await oneShot(
      port,
      'GET /missing HTTP/1.1\r\nHost: ' + hostHeader(port) + '\r\nConnection: close\r\n\r\n',
      'get-missing',
      false
    ));

    // 7: GET /chunked
    probes.push(await oneShot(
      port,
      'GET /chunked HTTP/1.1\r\nHost: ' + hostHeader(port) + '\r\nConnection: close\r\n\r\n',
      'get-chunked',
      false
    ));

    // 8: POST /echo with a chunked request body.
    probes.push(await oneShot(
      port,
      'POST /echo HTTP/1.1\r\n' +
        'Host: ' + hostHeader(port) + '\r\n' +
        'Content-Type: text/plain\r\n' +
        'Transfer-Encoding: chunked\r\n' +
        'Connection: close\r\n\r\n' +
        '6\r\nchunky\r\n0\r\n\r\n',
      'post-echo-chunked',
      false
    ));
  } finally {
    await stopServer(server);
  }

  const out = {probes};
  const dir = path.dirname(outPath);
  if (dir) mkdirSync(dir, {recursive: true});
  writeFileSync(outPath, JSON.stringify(out, null, 2) + '\n', 'utf8');
  console.log('parity: wrote ' + probes.length + ' probes to ' + outPath);
  for (const p of probes) {
    console.log('  ' + p.name + ' | ' + p.statusLine + ' | body=' + Buffer.from(p.bodyB64, 'base64').length + 'B');
  }
}

main().catch((e) => {
  console.error('parity: FAIL: ' + (e && e.stack ? e.stack : e));
  process.exit(1);
});
