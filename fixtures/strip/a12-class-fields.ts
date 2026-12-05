class Counter {
  count: number = 0;
  label: string;
  constructor(label: string) {
    this.label = label;
  }
  inc(n: number): number {
    return (this.count += n);
  }
}
const c = new Counter('calls');
c.inc(2);
console.log('strip a12: ' + c.label + '=' + c.count);
