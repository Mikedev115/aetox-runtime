import { readFileSync } from 'node:fs';

const target = process.argv[1];
console.log('READ-OK', JSON.stringify(readFileSync(target, 'utf8').slice(0, 40).trim()));
