// The Node half of the dgram comparison: bind the port, echo the first
// datagram straight back to whoever sent it, then exit.
//
//   node fixtures/dgram/peer.mjs
//
// The port is fixed so `echo.mjs` can be run with the command the compat table
// promises, with no arguments on either side.
import dgram from 'node:dgram';

const PORT = Number(process.argv[2] || 41234);
const sock = dgram.createSocket('udp4');

sock.on('error', (e) => {
  console.error(`peer error: ${e.message}`);
  process.exit(1);
});

sock.on('message', (msg, rinfo) => {
  console.log(`peer got ${msg.length} bytes from ${rinfo.address}:${rinfo.port}`);
  sock.send(msg, rinfo.port, rinfo.address, (err) => {
    if (err) {
      console.error(`peer send: ${err.message}`);
      process.exit(1);
    }
    sock.close(() => process.exit(0));
  });
});

sock.bind(PORT, '127.0.0.1', () => {
  const a = sock.address();
  console.log(`peer listening ${a.address}:${a.port} (${a.family})`);
});
