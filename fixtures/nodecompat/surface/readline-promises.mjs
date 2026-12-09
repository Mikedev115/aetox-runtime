// `readline/promises`: the three names, an interface whose `question` answers a
// promise, and an async iterator that ends rather than hanging a job.
import readlinePromises from "node:readline/promises";
import readline from "node:readline";
import { Readable, Writable } from "node:stream";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("keys", Object.keys(readlinePromises).sort());
say("Interface is a function", typeof readlinePromises.Interface);
say("Readline is a function", typeof readlinePromises.Readline);
say("createInterface is a function", typeof readlinePromises.createInterface);

// A stream that never produces a line is what a job's stdin is: nothing to
// read, so a question waits until the interface closes.
const input = new Readable({ read() {} });
const output = new Writable({
  write(chunk, enc, cb) {
    cb();
  },
});
const rl = readlinePromises.createInterface({ input, output });
say("instance of Interface", rl instanceof readlinePromises.Interface);
say("has an async iterator", typeof rl[Symbol.asyncIterator]);
const pending = rl.question("name? ");
say("question returns a thenable", typeof pending.then);
// Nothing answers it, and closing the interface is where the question ends.
pending.catch(() => {});
rl.close();

const input2 = new Readable({ read() {} });
const rl2 = readlinePromises.createInterface({ input: input2, output });
const it = rl2[Symbol.asyncIterator]();
rl2.close();
const first = await it.next();
say("iterator done after close", first.done === true);
