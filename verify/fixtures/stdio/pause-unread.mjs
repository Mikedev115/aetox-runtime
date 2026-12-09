// Looks at process.stdin and never reads it. Node's stdin is a paused stream,
// so this program must end on its own with the pipe still open — a reader that
// held the loop would hang until the writer closed.
process.stdout.write('isTTY ' + Boolean(process.stdin.isTTY) + '\n');
setTimeout(() => process.stdout.write('done\n'), 10);
