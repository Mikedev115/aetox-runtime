const prev: string = 'leak18';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak19'] = 'x';
console.log('isolation: case 19 done');
