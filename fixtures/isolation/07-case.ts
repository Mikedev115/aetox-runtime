const prev: string = 'leak06';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak07'] = 'x';
console.log('isolation: case 07 done');
