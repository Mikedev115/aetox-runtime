const order: string[] = [];
queueMicrotask(() => {
  order.push('microtask');
});
setTimeout(() => {
  order.push('timeout0');
  setImmediate(() => {
    order.push('immediate');
    console.log('api timers: ' + order.join('>'));
  });
}, 0);
const iv = setInterval(() => {
  order.push('interval-should-not-fire');
}, 50);
clearInterval(iv);
const t = setTimeout(() => {
  order.push('cleared-should-not-fire');
}, 50);
clearTimeout(t);
