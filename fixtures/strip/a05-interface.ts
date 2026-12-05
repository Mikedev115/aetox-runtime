interface Pair {
  a: number;
  b?: number;
}
const p: Pair = { a: 1, b: 2 };
console.log('strip a05: ' + p.a + ',' + p.b);
