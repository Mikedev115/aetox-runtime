// rt-core smoke for Wave B: load the real svelte@5.60.2 compiler out of the store.
import { compile } from 'svelte/compiler';

console.log('typeof compile:', typeof compile);

const out = compile('<h1>hi</h1>', { generate: 'client' });
console.log('js.code.length:', out.js.code.length);
console.log('first line:', out.js.code.split('\n')[0]);
