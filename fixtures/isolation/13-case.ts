const prev: string = 'leak12';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak13'] = 'x';
console.log('isolation: case 13 done');
