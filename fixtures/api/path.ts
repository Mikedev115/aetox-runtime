import * as path from 'node:path';
console.log('api path: join=' + path.join('a', 'b', 'c.txt'));
console.log('api path: dirname=' + path.dirname('/x/y/z.txt'));
console.log('api path: basename=' + path.basename('/x/y/z.txt'));
console.log('api path: extname=' + path.extname('/x/y/z.txt'));
console.log('api path: sep=' + path.sep);
console.log('api path: resolve=' + path.resolve('/a', 'b'));
console.log('api path: posix-join=' + path.posix.join('a', 'b', '..', 'c'));
