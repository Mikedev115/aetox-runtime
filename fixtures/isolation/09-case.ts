const prev: string = 'leak08';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak09'] = 'x';
console.log('isolation: case 09 done');
