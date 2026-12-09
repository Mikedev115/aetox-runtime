// Every line here runs, and the imported module is measured on its own: the
// `--coverage` summary for this file has to be lines-n/n and functions-n/n.
import { add } from './lib.mjs';

const total = add(2, 3);

function shout(n) {
    return 'total ' + n;
}

console.log(shout(total));
