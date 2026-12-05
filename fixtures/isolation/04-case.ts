const prev: string = 'leak03';
const seen: unknown = (globalThis as any)[prev];
if (seen !== undefined) {
  throw new Error('isolate leak: ' + prev + ' is visible');
}
(globalThis as any)['leak04'] = 'x';
console.log('isolation: case 04 done');
