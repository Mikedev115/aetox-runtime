// The upgrade event at the socket level, without `ws` in the way: a hand-written
// handshake goes up, the server answers 101 on the socket it was handed, and
// bytes after the handshake travel both directions. If this passes and the `ws`
// round trip does not, the gap is in what `ws` expects of a socket.
import http from "node:http";
import net from "node:net";

const port = 8798;
let failed = 0;
const check = (what, cond, extra) => {
  if (!cond) {
    console.log("FAIL " + what + (extra ? " (" + extra + ")" : ""));
    failed++;
  } else {
    console.log("ok   " + what);
  }
};

const server = http.createServer((req, res) => {
  res.writeHead(404);
  res.end("plain");
});
server.on("upgrade", (req, socket, head) => {
  socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: echo\r\nConnection: Upgrade\r\n\r\n");
  socket.on("data", (d) => socket.write("echo:" + d.toString()));
  if (head.length) socket.write("head:" + head.toString());
});
await new Promise((resolve) => server.listen(port, "127.0.0.1", resolve));

const reply = await new Promise((resolve) => {
  const c = net.connect(port, "127.0.0.1", () => {
    c.write("GET /x HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\nUpgrade: echo\r\n\r\n");
  });
  let buf = "";
  const timer = setTimeout(() => resolve("TIMEOUT " + JSON.stringify(buf)), 4000);
  c.on("data", (d) => {
    buf += d.toString();
    if (buf.indexOf("echo:ping") >= 0) {
      clearTimeout(timer);
      resolve(buf);
      return;
    }
    if (buf.indexOf("101") >= 0 && buf.indexOf("ping") < 0) c.write("ping");
  });
  c.on("error", (e) => {
    clearTimeout(timer);
    resolve("ERROR " + e.message);
  });
});

check("101 on the upgraded socket", reply.indexOf("101 Switching Protocols") >= 0, reply.slice(0, 80));
check("bytes both ways after upgrade", reply.indexOf("echo:ping") >= 0, reply.slice(0, 120));

await new Promise((resolve) => server.close(resolve));
if (failed) {
  console.log("http upgrade raw: " + failed + " FAILED");
  process.exit(1);
}
console.log("http upgrade raw: all checks passed");
