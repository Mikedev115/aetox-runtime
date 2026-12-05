const prev: string = 'leak04';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak05'] = 'x';
console.log('isolation: case 05 done');
