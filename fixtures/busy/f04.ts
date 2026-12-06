// Ten files that each burn 200 ms: the corpus that measures the scheduler
// itself, with file start-up and host start-up held constant on both sides.
const until = Date.now() + 200
let n = 0
while (Date.now() < until) n++
if (n < 0) console.log(n)
