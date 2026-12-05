const prev: string = 'leak13';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak14'] = 'x';
console.log('isolation: case 14 done');
