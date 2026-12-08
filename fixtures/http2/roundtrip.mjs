// The parts of `node:http2` that a single request/response pair does not show:
// pseudo-headers as the server sees them, `additionalHeaders` arriving as
// trailers, `setEncoding`, the wire stream id, and the constants. Both ends are
// this runtime, so a failure is a failure of the implementation and not of the
// peer.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\http2\roundtrip.mjs
//
// Exit 0 means every check held.
import http2 from 'node:http2';
import fs from 'node:fs';

const cert = fs.readFileSync('fixtures/tls/cert.pem', 'utf8');
const key = fs.readFileSync('fixtures/tls/key.pem', 'utf8');

const results = [];
function check(name, fn) {
  try {
    fn();
    results.push('ok ' + name);
  } catch (e) {
    results.push('FAIL ' + name + ': ' + (e && e.message));
    process.exitCode = 1;
  }
}
function eq(name, got, want) {
  check(name, () => {
    if (got !== want) throw new Error('got ' + JSON.stringify(got) + ', want ' + JSON.stringify(want));
  });
}

const server = http2.createSecureServer({cert, key});

const seen = {};
server.on('stream', (stream, headers) => {
  const path = headers[':path'];
  seen[path] = {
    method: headers[':method'],
    scheme: headers[':scheme'],
    authority: headers[':authority'],
    custom: headers['x-custom'],
  };
  if (path === '/echo') {
    const chunks = [];
    stream.on('data', (c) => chunks.push(c));
    stream.on('end', () => {
      stream.respond({':status': 200, 'content-type': 'text/plain'});
      stream.end(Buffer.concat(chunks));
    });
    return;
  }
  if (path === '/trailers') {
    stream.respond({':status': 200, 'content-type': 'text/plain'});
    stream.additionalHeaders({'x-trailer': 'yes'});
    stream.end('done');
    return;
  }
  stream.respond({':status': 200, 'content-type': 'text/plain'});
  stream.end('hi');
});

server.on('error', (e) => {
  console.log('FAIL server: ' + e.message);
  process.exit(1);
});

server.listen(0, '127.0.0.1', () => {
  const port = server.address().port;
  const session = http2.connect('https://127.0.0.1:' + port, {rejectUnauthorized: false});

  session.on('error', (e) => {
    console.log('FAIL client: ' + e.message);
    process.exit(1);
  });

  session.on('connect', () => {
    const steps = [
      () => {
        const req = session.request({':path': '/', 'x-custom': 'one'});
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
          eq('status is a number', typeof status, 'number');
          eq('status 200', status, 200);
          eq('body via setEncoding', body, 'hi');
          eq('server saw :method', seen['/'] && seen['/'].method, 'GET');
          eq('server saw :scheme', seen['/'] && seen['/'].scheme, 'https');
          eq('server saw :authority', seen['/'] && seen['/'].authority, '127.0.0.1:' + port);
          eq('server saw a custom header', seen['/'] && seen['/'].custom, 'one');
          eq('stream id is a client id', typeof req.id === 'number' && req.id > 0 && req.id % 2 === 1, true);
          steps[1]();
        });
        req.end();
      },
      () => {
        const req = session.request({':method': 'POST', ':path': '/echo'});
        req.setEncoding('utf8');
        let body = '';
        req.on('data', (d) => {
          body += d;
        });
        req.on('end', () => {
          eq('post body echoed', body, 'hello');
          steps[2]();
        });
        req.end('hello');
      },
      () => {
        const req = session.request({':path': '/trailers'});
        req.setEncoding('utf8');
        let body = '';
        let trailer = null;
        req.on('data', (d) => {
          body += d;
        });
        req.on('trailers', (h) => {
          trailer = h['x-trailer'];
        });
        req.on('end', () => {
          eq('trailer body', body, 'done');
          eq('additionalHeaders arrived as a trailer', trailer, 'yes');
          steps[3]();
        });
        req.end();
      },
      () => {
        check('constants', () => {
          if (http2.constants.HTTP2_HEADER_STATUS !== ':status') throw new Error('HTTP2_HEADER_STATUS');
          if (http2.constants.HTTP2_HEADER_METHOD !== ':method') throw new Error('HTTP2_HEADER_METHOD');
          if (http2.constants.HTTP2_HEADER_PATH !== ':path') throw new Error('HTTP2_HEADER_PATH');
          if (http2.constants.HTTP2_HEADER_AUTHORITY !== ':authority') throw new Error('HTTP2_HEADER_AUTHORITY');
          if (http2.constants.NGHTTP2_CANCEL !== 8) throw new Error('NGHTTP2_CANCEL');
          if (http2.constants.HTTP2_METHOD_POST !== 'POST') throw new Error('HTTP2_METHOD_POST');
        });
        session.close();
        server.close(() => {
          for (const line of results) console.log(line);
          process.exit(process.exitCode || 0);
        });
      },
    ];
    steps[0]();
  });
});

setTimeout(() => {
  console.log('TIMEOUT');
  process.exit(2);
}, 15000);
