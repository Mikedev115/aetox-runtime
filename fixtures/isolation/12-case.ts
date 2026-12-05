const prev: string = 'leak11';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak12'] = 'x';
console.log('isolation: case 12 done');
