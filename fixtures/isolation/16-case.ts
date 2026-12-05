const prev: string = 'leak15';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak16'] = 'x';
console.log('isolation: case 16 done');
