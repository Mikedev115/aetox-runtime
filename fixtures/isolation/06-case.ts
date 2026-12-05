const prev: string = 'leak05';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak06'] = 'x';
console.log('isolation: case 06 done');
