// RFC 6455 in both directions, on both runtimes.
//
// One file, two roles. `server` accepts one connection, echoes every message
// with the same type it arrived as, and answers a ping the way the protocol
// says to; `client` sends one text, one binary and one ping, and prints what
// came back. Run it once per side and the pair proves the wire:
//
//   node  fixtures/ws/roundtrip.mjs server 8791      aetox-rt run ... client 8791
//   aetox-rt run ... server 8791                     node  fixtures/ws/roundtrip.mjs client 8791
//
// The lines are prefixed by role, so a diff of the two runs compares the same
// role played by the two runtimes — the cross-runtime pair is the whole point,
// a diff between a server's lines and a client's would say nothing.
//
// `ws` (the package a real project uses) is the node half. It lives in the
// frontend's node_modules, so node's `require` starts from there instead of
// from this file's own directory. This runtime needs none of it: its halves are
// the `WebSocket` and `WebSocketServer` globals.
import http from 'node:http';
import { createRequire } from 'node:module';

const AETOX = typeof globalThis.__aetox === 'object';
const FRONTEND = 'D:/Aetox/Aetox/desktop/frontend';
const ws = AETOX ? null : createRequire(FRONTEND + '/package.json')('ws');
if (!AETOX && !ws.WebSocket) throw new Error('the ws package did not load');

const role = process.argv[2];
const port = Number(process.argv[3] || 8791);
const say = (...a) => console.log(a.join(' '));
const hex = (u8) => Buffer.from(u8).toString('hex');
const TIMEOUT = setTimeout(() => {
  say(role, 'FAILED timed out');
  process.exit(2);
}, 15000);

// The three messages, fixed so both runtimes send the same bytes: text that is
// multi-byte UTF-8, binary that is not valid UTF-8 at all, and a ping payload.
const TEXT = 'hello ☃';
const BIN = Uint8Array.from([0x00, 0x01, 0xff, 0xfe, 0x80, 0x7f]);
const PING = 'ping-payload';

if (role === 'server') {
  const ServerClass = AETOX ? globalThis.WebSocketServer : ws.WebSocketServer;
  const server = http.createServer((request, res) => {
    res.statusCode = 200;
    res.end('a websocket server answers this much over http');
  });
  const wss = new ServerClass({ server });
  wss.on('connection', (sock, request) => {
    say('server', 'connection path=' + request.url, 'protocol=' + JSON.stringify(sock.protocol || ''));
    sock.on('message', (data, isBinary) => {
      if (isBinary) {
        const u8 = data instanceof Uint8Array ? data : new Uint8Array(data);
        say('server', 'message binary', hex(u8));
        // Echo with the same type, byte for byte: a server that turned binary
        // into a string would come back as text and the client would notice.
        sock.send(u8);
      } else {
        const text = typeof data === 'string' ? data : Buffer.from(data).toString('utf8');
        say('server', 'message text', JSON.stringify(text));
        sock.send(text);
      }
    });
    sock.on('ping', (data) => {
      say(
        'server',
        'ping',
        JSON.stringify(typeof data === 'string' ? data : Buffer.from(data).toString('utf8'))
      );
    });
    sock.on('close', (code) => {
      say('server', 'close code=' + code);
      wss.close();
      server.close();
      clearTimeout(TIMEOUT);
      // One turn for the last line to be written before the process goes.
      setTimeout(() => process.exit(0), 20);
    });
  });
  server.listen(port, '127.0.0.1', () => {
    say('server', 'listening', port);
  });
} else if (role === 'client') {
  const url = 'ws://127.0.0.1:' + port + '/echo';
  const got = { text: false, binary: false, pong: false };
  const ready = () => got.text && got.binary && got.pong;
  const done = () => {
    if (!got.text || !got.binary || !got.pong) return;
    clearTimeout(TIMEOUT);
    say('client', 'close code=1000 clean=true');
    client.close(1000, 'done');
    setTimeout(() => process.exit(0), 50);
  };

  const client = AETOX ? new globalThis.WebSocket(url) : new ws.WebSocket(url);
  // A WHATWG WebSocket hands a binary message over as a Blob unless it is told
  // otherwise; `ws` hands over a Buffer by default. Both are asked for bytes.
  client.binaryType = AETOX ? 'arraybuffer' : 'nodebuffer';
  // The same facts on the two shapes, and they really are two shapes: `ws` is
  // an EventEmitter, so a listener receives the arguments the library passes
  // (a code and a reason, a pong's payload); this runtime's `WebSocket` is a
  // WHATWG event target, so a listener receives one event object. `ws` has an
  // `addEventListener` too, but its events stop at the four browser ones —
  // 'pong' is only on the emitter — so the emitter is what is used when there
  // is one.
  // `ws` hands a text message over as a Buffer with `isBinary` false — the flag
  // is the contract, not `typeof data` — so the emitter's message event is
  // normalised to "a string, or bytes", which is what the WHATWG side already
  // says. Without this the same test would read `ws`'s text as binary and this
  // runtime's as text, and compare nothing.
  const on =
    typeof client.on === 'function'
      ? (type, fn) =>
          client.on(type, (data, isBinary) =>
            type === 'message' && !isBinary && typeof data !== 'string'
              ? fn(Buffer.from(data).toString('utf8'))
              : fn(data)
          )
      : (type, fn) =>
          client.addEventListener(type, (ev) => {
            if (type === 'message') fn(ev.data);
            else if (type === 'pong' || type === 'ping') fn(ev.data);
            else fn(ev);
          });

  on('open', () => {
    say('client', 'open protocol=' + JSON.stringify(client.protocol || ''));
    client.send(TEXT);
    client.send(BIN);
    client.ping(PING);
  });
  on('message', (data) => {
    if (typeof data === 'string') {
      say('client', 'text', JSON.stringify(data));
      got.text = data === TEXT;
      if (!got.text) say('client', 'FAILED text mismatch');
      done();
      return;
    }
    const u8 = new Uint8Array(data);
    say('client', 'binary', hex(u8));
    got.binary = Buffer.compare(Buffer.from(u8), Buffer.from(BIN)) === 0;
    if (!got.binary) say('client', 'FAILED binary mismatch');
    done();
  });
  on('pong', (data) => {
    const text = typeof data === 'string' ? data : Buffer.from(data).toString('utf8');
    say('client', 'pong', JSON.stringify(text));
    got.pong = text === PING;
    if (!got.pong) say('client', 'FAILED pong mismatch');
    done();
  });
  on('error', (err) => {
    say('client', 'FAILED error', String((err && err.message) || err));
    process.exit(1);
  });
  on('close', (a) => {
    // A close the fixture did not ask for is the connection failing. `ws`
    // passes the code as the first argument; the event target shape carries it
    // on the event.
    const code = typeof a === 'number' ? a : a && a.code;
    if (!(got.text && got.binary && got.pong)) {
      say('client', 'FAILED closed early code=' + code);
      process.exit(1);
    }
  });
} else {
  say('usage: roundtrip.mjs server|client [port]');
  process.exit(2);
}
