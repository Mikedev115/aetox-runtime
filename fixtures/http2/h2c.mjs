// `http2.createServer()`: h2 without TLS, which is a different driver path
// (the cleartext socket through the same pump) and a different client URL
// scheme. Both ends are this runtime.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 fixtures\http2\h2c.mjs
import http2 from 'node:http2';

const server = http2.createServer();
let ok = 0;

server.on('stream', (stream, headers) => {
  if (headers[':path'] !== '/plain') {
    stream.respond({':status': 404});
    stream.end('no');
    return;
  }
  stream.respond({':status': 200, 'content-type': 'text/plain'});
  stream.end('h2c ' + headers[':method']);
});

server.on('error', (e) => {
  console.log('FAIL server: ' + e.message);
  process.exit(1);
});

server.listen(0, '127.0.0.1', () => {
  const port = server.address().port;
  const session = http2.connect('http://127.0.0.1:' + port);
  session.on('error', (e) => {
    console.log('FAIL client: ' + e.message);
    process.exit(1);
  });
  session.on('connect', () => {
    const req = session.request({':path': '/plain'});
    req.setEncoding('utf8');
    let status = 0;
    let body = '';
    req.on('response', (h) => {
      status = h[':status'];
    });
    req.on('data', (d) => {
      body += d;
    });
    req.on('end', () => {
      if (status === 200) {
        console.log('ok h2c status');
        ok++;
      } else {
        console.log('FAIL h2c status: ' + status);
      }
      if (body === 'h2c GET') {
        console.log('ok h2c body');
        ok++;
      } else {
        console.log('FAIL h2c body: ' + JSON.stringify(body));
      }
      session.close();
      server.close(() => {
        console.log('h2c ok ' + ok + ' checks');
        process.exit(ok === 2 ? 0 : 1);
      });
    });
    req.end();
  });
});

setTimeout(() => {
  console.log('TIMEOUT');
  process.exit(2);
}, 10000);
