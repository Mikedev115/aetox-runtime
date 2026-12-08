// No await, no timer, no allocation: the loop never gives the thread a chance
// to notice anything except V8's own termination interrupt.
let n = 0;
for (;;) {
  n = (n + 1) % 1000003;
}
