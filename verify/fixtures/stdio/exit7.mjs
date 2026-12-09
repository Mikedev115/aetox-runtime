// node's own status, not an error: `exit 7` and nothing on stderr.
console.log('before exit');
process.exit(7);
console.log('not reached');
