// A plain test file — it imports nothing from the test runner, so
// `aetox-rt test` runs it as an entry of its own and the coverage it reports is
// measured against this file, not against a bundle.
function label(n) {
    if (n % 2 === 0) {
        return 'even';
    }
    return 'odd';
}

if (label(4) !== 'even') {
    throw new Error('label(4) is wrong');
}
