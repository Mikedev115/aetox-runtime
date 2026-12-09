// The value case: one number printed through an imported module, so the proof
// covers the bundle inlining a relative import rather than only the entry.
import { square } from './math.mjs';

console.log('value', square(7));
