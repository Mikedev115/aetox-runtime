const prev: string = 'leak02';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak03'] = 'x';
console.log('isolation: case 03 done');
