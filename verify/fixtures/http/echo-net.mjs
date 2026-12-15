import net from 'node:net';

// Plain node:net keep-alive HTTP responder: parses complete requests on a
// connection and answers each with a constant HTTP/1.1 response (the same
// status line/headers/body the http fixture server.mjs produces for its
// 200 text/plain 'hello'). No request parsing beyond framing is done.
const port = Number(process.argv[2] || 18080);
const RESPONSE = Buffer.from(
  'HTTP/1.1 200 OK\r\n' +
  'content-type: text/plain\r\n' +
  'Content-Length: 5\r\n' +
  'Connection: keep-alive\r\n' +
  '\r\n' +
  'hello',
  'latin1',
);

const server = net.createServer((socket) => {
  socket.setNoDelay(true);
  let buf = Buffer.alloc(0);
  socket.on('data', (chunk) => {
    buf = buf.length ? Buffer.concat([buf, chunk]) : chunk;
    for (;;) {
      const headEnd = buf.indexOf('\r\n\r\n');
      if (headEnd === -1) break;
      const head = buf.subarray(0, headEnd).toString('latin1');
      let contentLength = 0;
      for (const line of head.split('\r\n').slice(1)) {
        const i = line.indexOf(':');
        if (i === -1) continue;
        if (line.slice(0, i).trim().toLowerCase() === 'content-length') {
          const n = Number(line.slice(i + 1).trim());
          if (Number.isFinite(n) && n > 0) contentLength = n;
        }
      }
      const total = headEnd + 4 + contentLength;
      if (buf.length < total) break;
      buf = buf.subarray(total);
      socket.write(RESPONSE);
    }
  });
  socket.on('error', () => {});
  socket.on('end', () => socket.end());
});

server.listen(port, '127.0.0.1', () => console.log('LISTENING', port));
