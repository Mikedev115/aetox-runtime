// The program fixtures/inspector/cdp.mjs attaches to.
//
// The marker on the line below is where the client stops the program: the
// client reads this file to find that line, so editing the program moves the
// breakpoint with it instead of leaving a stale line number behind.

function add(a, b) {
  const sum = a + b; // cdp:breakpoint
  return sum;
}

const first = add(2, 3);
console.log(`first=${first}`);

const second = add(40, 2);
console.log(`second=${second}`);

console.log("target done");
