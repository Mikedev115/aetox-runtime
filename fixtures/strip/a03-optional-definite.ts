function greet(name?: string): string {
  return 'hi ' + (name === undefined ? 'anon' : name);
}
class Box {
  value!: number;
}
const b = new Box();
b.value = 5;
console.log('strip a03: ' + greet() + ' ' + greet('mike') + ' box=' + b.value);
