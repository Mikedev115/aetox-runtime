export { x } from './lib-x.ts';
import { x as value } from './lib-x.ts';
console.log('esm reexport: x=' + value);
