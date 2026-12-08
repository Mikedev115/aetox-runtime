// The specifier shapes a bare package name does not cover: a `.js` specifier
// that names a `.ts` source (what a NodeNext TypeScript project writes), the
// `#` imports map beside it, and a package that only exists in the job's store
// (`.aetox-rt/store/node_modules`).
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* ^
//     D:\Aetox\aetox-runtime\fixtures\resolve\src\main.ts
//
// Printed: `resolve fixture: util,util,util,store`
import { name as a } from './util.js';
import { name as b } from '#util';
import { name as c } from '#sub/util';
import { stamp } from 'storefixture';

console.log('resolve fixture: ' + [a, b, c, stamp].join(','));
