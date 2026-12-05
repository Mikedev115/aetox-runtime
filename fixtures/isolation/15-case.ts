const prev: string = 'leak14';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak15'] = 'x';
console.log('isolation: case 15 done');
