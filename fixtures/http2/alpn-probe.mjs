// What the server actually agrees to, asked directly rather than inferred from
// a request: four TLS handshakes, each offering a different ALPN list, and the
// protocol that came back. A server with `allowHTTP1` must answer `h2` to any
// client that offers it, and `http/1.1` only to a client that cannot.
//
//   node fixtures\http2\alpn-probe.mjs <port>
import tls from 'node:tls';

const port = Number(process.argv[2]);
const lists = [['h2'], ['h2', 'http/1.1'], ['http/1.1', 'h2'], ['http/1.1']];

let i = 0;
function next() {
  if (i >= lists.length) {
    process.exit(0);
  }
  const list = lists[i++];
  const sock = tls.connect(
    {host: '127.0.0.1', port: port, ALPNProtocols: list, rejectUnauthorized: false},
    () => {
      console.log('offered ' + list.join(',') + ' -> ' + sock.alpnProtocol);
      sock.destroy();
      next();
    }
  );
  sock.on('error', (e) => {
    console.log('offered ' + list.join(',') + ' -> ERROR ' + e.message);
    next();
  });
}

next();
