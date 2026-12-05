const prev: string = 'leak17';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak18'] = 'x';
console.log('isolation: case 18 done');
