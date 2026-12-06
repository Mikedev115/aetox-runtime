// `fs` is implemented, `copyFileSync` is not. V8 refuses the named import at
// link time and names the export; the runtime adds the way out. Node runs the
// same file, so the alternative is testable.
import { copyFileSync } from 'node:fs';

console.log('copyFileSync:', typeof copyFileSync);
