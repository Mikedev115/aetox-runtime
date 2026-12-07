// The server side of the wire test: an http server on an OS-assigned port that
// prints that port as `PORT <n>` and answers /hey and /echo.
//
// It exits on its own after 20 s so a driver that fails never leaves a socket
// holding the harness open.
import http from 'node:http';

const server = http.createServer((req, res) => {
  if (req.method === 'GET' && req.url === '/hey') {
    res.writeHead(200, {'content-type': 'text/plain'});
    res.end('hey');
    return;
  }
  if (req.method === 'POST' && req.url === '/echo') {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const body = Buffer.concat(chunks);
      res.writeHead(200, {
        'content-type': 'text/plain',
        'x-body-length': String(body.length),
        'x-request-transfer-encoding': String(req.headers['transfer-encoding'] || ''),
      });
      res.end(body);
    });
    return;
  }
  res.writeHead(404, {'content-type': 'text/plain'});
  res.end('no');
});

server.on('error', (e) => {
  console.log('ERROR ' + e.message);
});

server.listen(0, '127.0.0.1', () => {
  console.log('PORT ' + server.address().port);
});

setTimeout(() => {
  server.close(() => process.exit(0));
}, 20000);
