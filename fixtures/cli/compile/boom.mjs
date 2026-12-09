// The throw case: a compiled program has to end exactly as `run` ends — the
// same event, the same code, the same message, the same exit status.
function fail() {
    throw new Error('boom');
}

fail();
