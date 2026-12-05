function deco(_t: unknown): void {}
@deco
class Thing {}
console.log('strip r04: ' + typeof Thing);
