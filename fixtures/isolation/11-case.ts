const prev: string = 'leak10';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak11'] = 'x';
console.log('isolation: case 11 done');
