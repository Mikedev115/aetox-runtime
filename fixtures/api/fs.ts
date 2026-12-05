import { mkdirSync, writeFileSync, readFileSync, existsSync, readdirSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const dir = fileURLToPath(new URL('../../.aetox-rt/tmp/api/', import.meta.url));
mkdirSync(dir, { recursive: true });
const fa = dir + 'fs-probe-a.txt';
const fb = dir + 'fs-probe-b.txt';
writeFileSync(fa, 'alpha\nbeta\n');
writeFileSync(fb, 'gamma\n');
console.log('api fs: exists=' + existsSync(fa));
console.log('api fs: lines=' + String(readFileSync(fa, 'utf8')).split('\n').filter((l) => l.length > 0).length);
console.log('api fs: first=' + String(readFileSync(fa, 'utf8')).split('\n')[0]);
console.log('api fs: is-file=' + statSync(fa).isFile());
console.log('api fs: size=' + statSync(fa).size);
const names = readdirSync(dir).filter((n) => n.indexOf('fs-probe-') === 0).sort();
console.log('api fs: listing=' + names.join(','));
