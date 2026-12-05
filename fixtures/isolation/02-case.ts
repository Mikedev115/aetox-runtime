const prev: string = 'leak01';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak02'] = 'x';
console.log('isolation: case 02 done');
