import vm from 'node:vm';
const c = vm.createContext({});
vm.runInContext('this.x = 1', c);
console.log('typeof after set:', vm.runInContext('typeof x', c));
console.log('value:', vm.runInContext('x + 41', c));
const c2 = vm.createContext({ y: 5 });
console.log('copied y:', vm.runInContext('2 + 2', c2));
console.log('read y:', vm.runInContext('typeof y', c2));
