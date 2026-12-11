// Three of these run in the pool check: enough work to be a job, nothing that
// depends on the machine or on the clock.
const parts = [];
for (let i = 0; i < 200; i++) parts.push(i * 2);
console.log("job", parts.length, parts[199]);
