type Num = number;
type Fn = (n: number) => number;
const double: Fn = (n) => n * 2;
const v: Num = 9;
console.log('strip a06: ' + double(v));
