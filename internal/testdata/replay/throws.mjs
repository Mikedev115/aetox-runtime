// A job that fails: the replay must reproduce the same job.error code and the
// same source location, not only the stdout before it.
console.log('before the throw');
throw new Error('replay me');
