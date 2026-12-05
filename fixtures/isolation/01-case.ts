const prev: string = 'leak00';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak01'] = 'x';
console.log('isolation: case 01 done');
