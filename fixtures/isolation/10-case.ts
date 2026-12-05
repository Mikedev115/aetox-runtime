const prev: string = 'leak09';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak10'] = 'x';
console.log('isolation: case 10 done');
