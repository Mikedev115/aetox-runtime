function id<T>(v: T): T {
  return v;
}
const n = id<number>(7);
const s = id<string>('x');
console.log('strip a04: ' + n + s);
