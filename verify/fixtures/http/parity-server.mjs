// Deterministic node:http server for the raw-wire parity harness.
// Usage: node parity-server.mjs <port>   (prints `LISTENING <port>`)
import http from 'node:http';

const port = Number(process.argv[2] || 18080);

const server = http.createServer((req, res) => {
  const url = (req.url || '/').split('?')[0];

  if (req.method === 'HEAD' && url === '/') {
    res.writeHead(200, {'content-type': 'text/plain', 'content-length': '5'});
    res.end();
    return;
  }
  if (req.method === 'GET' && url === '/') {
    res.writeHead(200, {'content-type': 'text/plain'});
    res.end('hello');
    return;
  }
  if (req.method === 'GET' && url === '/custom') {
    res.writeHead(200, {'x-one': 'a', 'content-type': 'text/plain'});
    res.end('one');
    return;
  }
  if (req.method === 'GET' && url === '/chunked') {
    res.writeHead(200, {'content-type': 'text/plain'});
    res.write('ab');
    res.write('cd');
    res.end();
    return;
  }
  if (req.method === 'POST' && url === '/echo') {
    const chunks = [];
    let total = 0;
    req.on('data', (c) => {
      const u = c instanceof Uint8Array ? c : new Uint8Array(c);
      chunks.push(u);
      total += u.length;
    });
    req.on('end', () => {
      const out = new Uint8Array(total);
      let at = 0;
      for (const c of chunks) {
        out.set(c, at);
        at += c.length;
      }
      res.writeHead(200, {'content-type': 'text/plain'});
      res.end(out);
    });
    return;
  }
  if (req.method === 'GET' && url === '/missing') {
    res.writeHead(404, {'content-type': 'text/plain'});
    res.end('nope');
    return;
  }
  res.writeHead(404, {'content-type': 'text/plain'});
  res.end('nope');
});

server.listen(port, '127.0.0.1', () => {
  console.log('LISTENING', port);
});
