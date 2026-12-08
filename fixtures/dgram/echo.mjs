// The aetox-rt half: send one datagram to the Node peer, print the echoed
// payload and the peer's address:port, then exit 0.
//
//   .\bin\aetox-rt.exe run --allow-net=* fixtures/dgram/echo.mjs
//
// `--allow-net=*` is the grant the send needs; binding the local socket needs
// none. The exit code is the comparison: 0 only when the bytes came back whole.
import dgram from 'node:dgram';

const PORT = Number(process.argv[2] || 41234);
const PAYLOAD = 'ping-from-aetox';
const sock = dgram.createSocket('udp4');

sock.on('error', (e) => {
  console.error(`error: ${e.message}`);
  process.exit(1);
});

sock.on('message', (msg, rinfo) => {
  const text = msg.toString('utf8');
  console.log(`echo: ${text}`);
  console.log(`from: ${rinfo.address}:${rinfo.port}`);
  const ok = text === PAYLOAD && rinfo.port === PORT;
  sock.close(() => process.exit(ok ? 0 : 1));
});

sock.bind(0, '127.0.0.1', () => {
  const a = sock.address();
  console.log(`local: ${a.address}:${a.port} -> ${PORT}`);
  sock.send(PAYLOAD, PORT, '127.0.0.1', (err) => {
    if (err) {
      console.error(`send: ${err.message}`);
      sock.close(() => process.exit(1));
    }
  });
});
