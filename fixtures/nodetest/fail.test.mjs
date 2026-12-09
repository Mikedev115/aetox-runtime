// One test that passes and one that does not: every runner that runs this file
// has to report 1 pass, 1 fail and exit 1.
import { it } from 'node:test';
import assert from 'node:assert';

it('passes', () => {
  assert.strictEqual(2 + 2, 4);
});

it('fails on a wrong value', () => {
  assert.strictEqual(2 + 2, 5);
});
