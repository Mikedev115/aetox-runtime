import MagicString from 'magic-string';
const s = new MagicString('abc');
s.prepend('x');
console.log('pkg: ' + s.toString());
