// This file used to import `Serializer` from `node:v8`, because that was the
// missing API: the module shipped and the class did not. The class arrived
// (`js/node/v8.js`, over the V8 bridge), so the loader no longer refuses it and
// the case moved to the one API still absent: `node:repl`. The module is
// refused by name, the message carries the way out, and node runs the same
// file and prints `repl.start: function`.
import { start } from 'node:repl';

console.log('repl.start:', typeof start);
