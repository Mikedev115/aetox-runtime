// The reverse direction of the wire test: this runtime's `http2.connect`
// against node's server. It is client.mjs, run by the other runtime — one
// implementation of the client, so a difference in the output is a difference
// in the runtime and not in the test.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 fixtures\http2\aetox-client.mjs <port>
import './client.mjs';
