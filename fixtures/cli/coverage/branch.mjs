// Half of this file never runs: `pick` takes the first branch only, and
// `unused` is never called. A coverage report of this file that says every line
// ran is a report of nothing.
function pick(n) {
    if (n > 0) {
        return 'positive';
    }
    return 'not positive';
}

function unused() {
    return 'never called';
}

console.log(pick(1));
