// M6(b): the failure side of replay. The throw sits inside a function, so the
// `job.error` record has to carry a source `loc` that is not the entry's first
// line; a replay that reproduces the failure by luck rather than by record
// cannot also reproduce that `loc`.
function inner(n) {
  throw new Error('replay-fail: boom at ' + n);
}

inner(7);
