const prev: string = 'leak07';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak08'] = 'x';
console.log('isolation: case 08 done');
