interface Named {
  name: string;
}
class Cat implements Named {
  name: string = 'tom';
}
const c: Cat = new Cat();
console.log('strip a11: ' + c.name + ' implements Named');
