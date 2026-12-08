// The server half of the HTTP/2 wire test: a secure h2 server that answers
// three requests and prints one line per answer, in the same shape the client
// prints its side — so the two outputs are compared line for line.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\http2\server.mjs
//
// `allowHTTP1` is on, so `curl --http1.1` is answered by the same server
// through the http1 parser. The certificate is the test one under fixtures/tls
// (SAN: localhost, 127.0.0.1). It closes itself after 20 s.
import http2 from 'node:http2';
import fs from 'node:fs';

const cert = fs.readFileSync('fixtures/tls/cert.pem', 'utf8');
const key = fs.readFileSync('fixtures/tls/key.pem', 'utf8');

const server = http2.createSecureServer({cert, key, allowHTTP1: true});

function answer(stream, method, path, status, body) {
  stream.respond({':status': status, 'content-type': 'text/plain'});
  stream.end(body);
  console.log(method + ' ' + path + ' -> ' + status + ' ' + body);
}

server.on('stream', (stream, headers) => {
  const method = headers[':method'];
  const path = headers[':path'];
  if (method === 'POST' && path === '/echo') {
    const chunks = [];
    stream.on('data', (c) => chunks.push(c));
    stream.on('end', () => {
      const body = Buffer.concat(chunks).toString('utf8');
      answer(stream, method, path, 200, body);
    });
    return;
  }
  if (method === 'GET' && path === '/') {
    answer(stream, method, path, 200, 'hi');
    return;
  }
  answer(stream, method, path, 404, 'no');
});

// The HTTP/1.1 half of the same server: a client that negotiated http/1.1 is
// answered through `request`, exactly as an https server answers it. Node also
// emits `request` for an HTTP/2 stream (with the compat objects), so this
// handler answers only the HTTP/1.1 requests and lets `stream` answer the rest
// — otherwise the stream is answered twice and the second one is an error.
server.on('request', (req, res) => {
  if (req.httpVersion !== '1.1') return;
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    const body = Buffer.concat(chunks).toString('utf8');
    if (req.method === 'POST' && req.url === '/echo') {
      res.writeHead(200, {'content-type': 'text/plain'});
      res.end(body);
      console.log('HTTP1 ' + req.method + ' ' + req.url + ' -> 200 ' + body);
      return;
    }
    if (req.method === 'GET' && req.url === '/') {
      res.writeHead(200, {'content-type': 'text/plain'});
      res.end('hi');
      console.log('HTTP1 ' + req.method + ' ' + req.url + ' -> 200 hi');
      return;
    }
    res.writeHead(404, {'content-type': 'text/plain'});
    res.end('no');
    console.log('HTTP1 ' + req.method + ' ' + req.url + ' -> 404 no');
  });
});

server.on('error', (e) => {
  console.log('ERROR ' + e.message);
  process.exit(1);
});

server.listen(0, '127.0.0.1', () => {
  console.log('LISTENING ' + server.address().port);
});

setTimeout(() => {
  server.close(() => process.exit(0));
}, 20000);
