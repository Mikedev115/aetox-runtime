const prev: string = 'leak16';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak17'] = 'x';
console.log('isolation: case 17 done');
