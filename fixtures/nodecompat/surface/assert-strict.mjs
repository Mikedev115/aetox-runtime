// `assert/strict`: the same assertions with every comparison strict. What has
// to hold is that the loose names are the strict functions, and that a failure
// is an AssertionError with Node's code.
import strict from "node:assert/strict";
import loose from "node:assert";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("equal is strictEqual", strict.equal === loose.strictEqual);
say("deepEqual is deepStrictEqual", strict.deepEqual === loose.deepStrictEqual);
say("notEqual is notStrictEqual", strict.notEqual === loose.notStrictEqual);
say("strict is itself", strict.strict === strict);

say("ok(true) passes", (() => {
  try {
    strict.ok(true);
    return true;
  } catch (e) {
    return false;
  }
})());

say("'1' === 1 fails", (() => {
  try {
    strict.equal("1", 1);
    return "no throw";
  } catch (e) {
    return e.name + ":" + e.code;
  }
})());

say("deep {a:1} vs {a:'1'} fails", (() => {
  try {
    strict.deepEqual({ a: 1 }, { a: "1" });
    return "no throw";
  } catch (e) {
    return e.name + ":" + e.code;
  }
})());

say("throws catches", (() => {
  try {
    strict.throws(() => {
      throw new TypeError("x");
    });
    return true;
  } catch (e) {
    return false;
  }
})());

say("doesNotThrow passes", strict.doesNotThrow(() => 1) === undefined);
say("ifError(null)", strict.ifError(null) === undefined);
