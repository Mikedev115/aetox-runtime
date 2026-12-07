// `fs` is implemented, `openAsBlob` is not. V8 refuses the named import at link
// time and names the export; the runtime adds the way out. Node runs the same
// file, so the alternative is testable.
import { openAsBlob } from 'node:fs';

console.log('fs.openAsBlob:', typeof openAsBlob);
