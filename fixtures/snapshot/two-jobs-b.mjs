// Snapshot laziness guard — job B.
//
// A job's argv, env grant and clock belong to that job. Today the prelude is
// loaded again for every job, so reading them at load time looks harmless; once
// the prelude comes from a startup snapshot it is loaded once for the whole
// process and restored into every job after it, and a value read at load time
// is then the snapshot's job served to all of them. This file and its twin
// two-jobs-a.mjs are the proof that each job sees its own values and none of the
// other's. Both must pass before a snapshot exists: that is what makes them the
// regression guard for the snapshot step.
//
//   AETOX_JOB_TAG=a aetox-rt run --allow-env=AETOX_JOB_TAG fixtures/snapshot/two-jobs-a.mjs arg-a
//   AETOX_JOB_TAG=b aetox-rt run --allow-env=AETOX_JOB_TAG fixtures/snapshot/two-jobs-b.mjs arg-b
//   aetox-rt test fixtures/snapshot/    (both files, one process, argless jobs, no env grant)

const TAG = 'b';
const OTHER_TAG = 'a';
const SELF = 'two-jobs-b.mjs';
const OTHER_FILE = 'two-jobs-a.mjs';
const MY_ARG = 'arg-' + TAG;
const OTHER_ARG = 'arg-' + OTHER_TAG;
const ENV_NAME = 'AETOX_JOB_TAG';
const ABSENT = 'AETOX_JOB_ABSENT';

const fails = [];
function check(ok, what) {
  if (!ok) fails.push(what);
}

// The hook the host is to call at the start of every job. It only exists in a
// prelude that keeps the job's state lazily, so its absence here is the whole
// change missing from the binary on disk.
check(
  typeof globalThis.__aetoxResetJob === 'function',
  'the prelude publishes __aetoxResetJob'
);

// ------------------------------------------------------------------- argv
const argv = process.argv;
check(Array.isArray(argv), 'process.argv is an array');
check(argv[0] === 'aetox-rt', 'argv[0] is aetox-rt, saw ' + JSON.stringify(argv[0]));
check(String(argv[1]).endsWith(SELF), 'argv[1] names this file, saw ' + JSON.stringify(argv[1]));
check(
  !argv.some((a) => String(a).includes(OTHER_FILE)),
  'argv carries no trace of ' + OTHER_FILE + ': ' + JSON.stringify(argv)
);
check(!argv.includes(OTHER_ARG), 'argv does not carry ' + OTHER_ARG + ': ' + JSON.stringify(argv));
check(process.argv0 === 'aetox-rt', 'argv0 is aetox-rt, saw ' + JSON.stringify(process.argv0));
check(argv === process.argv, 'process.argv is the same array on every read');

const args = argv.slice(2);
let mode;
if (args.length === 0) {
  // a `test` job is given [execPath, entry] and nothing else: an argument left
  // over from another job would show up here.
  mode = 'test';
} else if (args.length === 1 && args[0] === MY_ARG) {
  mode = 'run';
} else {
  mode = 'bad-args';
  fails.push('argv[2..] is neither empty nor [' + MY_ARG + ']: ' + JSON.stringify(args));
}

// -------------------------------------------------------------------- env
let sawTag;
try {
  sawTag = process.env[ENV_NAME];
  check(
    sawTag === TAG,
    'process.env.' + ENV_NAME + ' is this job\'s ' + JSON.stringify(TAG) + ', saw ' + JSON.stringify(sawTag)
  );
  check(sawTag !== OTHER_TAG, 'process.env.' + ENV_NAME + ' is not job ' + OTHER_TAG + "'s value");
} catch (e) {
  // Ungranted (the `test` run grants nothing): the refusal must name the
  // variable and must not be a value — a leaked grant returns the other job's.
  const msg = String((e && e.message) || e);
  check(
    msg.indexOf('denied: env ') === 0,
    'reading ' + ENV_NAME + ' without a grant is refused, saw ' + JSON.stringify(msg)
  );
}

let absentThrown = null;
try {
  absentThrown = process.env[ABSENT];
} catch (e) {
  // expected: no grant names it, in either job
}
check(
  absentThrown === null,
  ABSENT + ' is refused rather than read, saw ' + JSON.stringify(absentThrown)
);
check(process.env === process.env, 'process.env is the same object on every read');

// A write the job makes is the job's, and has to survive the next read.
const WRITE = 'AETOX_SNAPSHOT_WRITE';
process.env[WRITE] = TAG;
check(
  process.env[WRITE] === TAG,
  'a write to process.env survives the next read, saw ' + JSON.stringify(process.env[WRITE])
);

// --------------------------------------------------------------- platform
const p = process.platform;
check(
  p === 'win32' || p === 'linux' || p === 'darwin',
  'process.platform is a name, saw ' + JSON.stringify(p)
);
check(process.platform === p, 'process.platform is stable across reads');

// ------------------------------------------------------------------- done
if (fails.length) {
  console.error('SNAPSHOT-JOB ' + TAG + ' FAIL (' + mode + '): ' + fails.join(' | '));
  console.error('  argv=' + JSON.stringify(process.argv));
  process.exit(1);
}
console.log(
  'SNAPSHOT-JOB ' +
    TAG +
    ' ok (' +
    mode +
    ')  argv=' +
    JSON.stringify(process.argv) +
    '  ' +
    ENV_NAME +
    '=' +
    (sawTag === undefined ? '<denied>' : sawTag) +
    '  platform=' +
    p
);
