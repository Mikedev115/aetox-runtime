// `v8` is implemented, `Serializer` is not. The loader refuses the named import
// at link time and names the export; the runtime adds the way out. Node runs the
// same file, so the alternative is testable.
import { Serializer } from 'node:v8';

console.log('v8.Serializer:', typeof Serializer);
