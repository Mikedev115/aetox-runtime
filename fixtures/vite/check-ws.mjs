// The server half of a WebSocket, which is the half Vite's HMR server is: the
// `ws` package does the handshake on the socket our http server hands it through
// the `upgrade` event, so this checks that handshake end to end — the 101, the
// Sec-WebSocket-Accept `ws` computes with `crypto.createHash('sha1')`, and a
// masked text frame echoed back as an unmasked one.
//
// The client here is hand-written on a raw socket on purpose. `ws`'s own client
// waits for the `upgrade` event on a `http.ClientRequest`, which this runtime
// does not emit — a browser is the client in Vite's dev server, and a browser
// speaks the wire protocol below.
const APP = "D:/Aetox/Aetox/desktop/frontend";
import http from "node:http";
import net from "node:net";
import crypto from "node:crypto";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { WebSocketServer } = require(APP + "/node_modules/ws");

let failed = 0;
const check = (what, cond, extra) => {
  if (!cond) {
    console.log("FAIL " + what + (extra ? " (" + extra + ")" : ""));
    failed++;
  } else {
    console.log("ok   " + what);
  }
};

const port = 8799;
const server = http.createServer((req, res) => {
  res.writeHead(404, { "content-type": "text/plain" });
  res.end("not a websocket");
});

let upgraded = null;
// `noServer`, which is how Vite attaches its HMR socket to its own http server.
const wss = new WebSocketServer({ noServer: true });
server.on("upgrade", (req, socket, head) => {
  upgraded = { url: req.url, header: req.headers.upgrade, headIsBytes: head instanceof Uint8Array, headLength: head.length };
  wss.handleUpgrade(req, socket, head, (client) => {
    client.on("message", (data) => client.send("echo:" + data.toString()));
  });
});

await new Promise((resolve) => server.listen(port, "127.0.0.1", resolve));

// A plain GET still reaches the request handler.
const plain = await new Promise((resolve, reject) => {
  const req = http.get({ host: "127.0.0.1", port, path: "/plain" }, (res) => {
    let body = "";
    res.on("data", (c) => (body += c));
    res.on("end", () => resolve({ status: res.statusCode, body }));
  });
  req.on("error", reject);
});
check("plain request still served", plain.status === 404 && plain.body === "not a websocket", JSON.stringify(plain));

const key = crypto.randomBytes(16).toString("base64");
const wantAccept = crypto.createHash("sha1").update(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest("base64");

const result = await new Promise((resolve) => {
  const c = net.connect(port, "127.0.0.1", () => {
    c.write(
      "GET /hmr?token=abc HTTP/1.1\r\n" +
        "Host: 127.0.0.1:" + port + "\r\n" +
        "Upgrade: websocket\r\n" +
        "Connection: Upgrade\r\n" +
        "Sec-WebSocket-Key: " + key + "\r\n" +
        "Sec-WebSocket-Version: 13\r\n\r\n"
    );
  });
  let buf = Buffer.alloc(0);
  let sentFrame = false;
  const timer = setTimeout(() => resolve({ why: "TIMEOUT", head: buf.toString("latin1").slice(0, 200) }), 5000);
  c.on("data", (d) => {
    buf = Buffer.concat([buf, d]);
    const text = buf.toString("latin1");
    if (!sentFrame && text.indexOf("\r\n\r\n") >= 0) {
      sentFrame = true;
      // One masked text frame "hi": FIN|opcode=1, mask+len, mask key, payload.
      c.write(Buffer.from([0x81, 0x82, 0x11, 0x22, 0x33, 0x44, 0x68 ^ 0x11, 0x69 ^ 0x22]));
    }
    if (text.indexOf("echo:hi") >= 0 || buf.length > 0 && buf.indexOf(Buffer.from("echo:hi")) >= 0) {
      clearTimeout(timer);
      resolve({ why: "ok", head: text });
    }
  });
  c.on("error", (e) => {
    clearTimeout(timer);
    resolve({ why: "ERROR " + e.message, head: "" });
  });
});

check("handshake answered", result.why === "ok", result.why);
check("101 Switching Protocols", result.head.indexOf("101") >= 0, result.head.split("\r\n")[0]);
check(
  "Sec-WebSocket-Accept matches",
  result.head.indexOf(wantAccept) >= 0,
  "want " + wantAccept + " in " + result.head.split("\r\n").slice(0, 6).join(" | ")
);
check("server saw the upgrade", upgraded !== null);
if (upgraded) {
  check("upgrade carried the url", upgraded.url === "/hmr?token=abc", upgraded.url);
  check("upgrade header is websocket", String(upgraded.header).toLowerCase() === "websocket", upgraded.header);
  check("head is bytes", upgraded.headIsBytes === true);
}

wss.close();
await new Promise((resolve) => server.close(resolve));
if (failed) {
  console.log("websocket: " + failed + " FAILED");
  process.exit(1);
}
console.log("websocket: all checks passed");
