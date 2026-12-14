// This file has moved twice, each time because the runtime closed the gap it
// named: `Serializer` from `node:v8` arrived over the V8 bridge, and then
// `node:repl` shipped. The case now names the API still absent: `node:wasi`,
// where the module is refused by name, the message carries the way out
// ("run with node"), and node runs the same file and prints
// `wasi.WASI: function`.
import { WASI } from 'node:wasi';

console.log('wasi.WASI:', typeof WASI);
