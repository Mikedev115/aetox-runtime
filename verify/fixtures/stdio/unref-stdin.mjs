// A resumed-then-unref'd stdin is not a reason to keep the process alive
// (nodejs.org/api/process.html: an unref'd handle does not hold the loop open).
process.stdin.resume();
process.stdin.unref();
process.stdout.write('unref\n');
