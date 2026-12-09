// The `node:test` surface, run by both `node --test` and this runtime.
//
// Nothing here is vitest-specific: this file imports describe/it/test and the
// hooks from node:test and asserts with node:assert, so the same file is the
// proof that both runners see one API. It passes everywhere, and the pass/fail
// counts it produces are what the two runs are compared on.
import nodeTest, { describe, it, test, before, after, beforeEach, afterEach } from 'node:test';
import { spec, tap, dot } from 'node:test/reporters';
import assert from 'node:assert';

const reporters = [spec, tap, dot];
assert.strictEqual(reporters.length, 3, 'node:test/reporters names three reporters');

describe('arithmetic', () => {
  it('adds', () => {
    assert.strictEqual(1 + 1, 2);
  });

  it('compares deep', () => {
    assert.deepStrictEqual([3 - 1], [2]);
  });

  it('awaits a timer', async () => {
    await new Promise((resolve) => setTimeout(resolve, 1));
    assert.strictEqual(2 * 3, 6);
  });

  it('is skipped on purpose', { skip: 'not today' }, () => {
    throw new Error('a skipped test must not run');
  });
});

describe('hooks and context', () => {
  const seen = [];
  let counter = 0;

  before(() => {
    seen.push('before');
  });
  after(() => {
    seen.push('after');
  });
  beforeEach(() => {
    counter += 1;
    seen.push('beforeEach');
  });
  afterEach(() => {
    seen.push('afterEach');
  });

  it('runs the before hook once and beforeEach per test', () => {
    assert.strictEqual(seen[0], 'before');
    assert.ok(counter >= 1);
  });

  it('plans its assertions', (t) => {
    t.plan(2);
    t.assert.strictEqual(counter, 2);
    t.assert.ok(seen.includes('beforeEach'));
  });

  it('reports a diagnostic', (t) => {
    t.diagnostic('counter is ' + counter);
    assert.strictEqual(counter, 3);
  });
});

test('a bare top-level test', () => {
  assert.strictEqual(typeof 'aetox', 'string');
});

test('the default export is the test function', () => {
  assert.strictEqual(typeof nodeTest, 'function');
  assert.strictEqual(nodeTest, test);
  assert.strictEqual(typeof nodeTest.describe, 'function');
  assert.strictEqual(typeof nodeTest.mock.fn, 'function');
});

test('mock records calls', (t) => {
  const fn = t.mock.fn((a, b) => a + b);
  assert.strictEqual(fn(1, 2), 3);
  assert.strictEqual(fn.mock.callCount(), 1);
  assert.deepStrictEqual(fn.mock.calls[0].arguments, [1, 2]);
  assert.deepStrictEqual(fn.mock.calls[0].result, 3);

  const target = {
    greet(name) {
      return 'hello ' + name;
    },
  };
  const spy = t.mock.method(target, 'greet');
  assert.strictEqual(target.greet('aetox'), 'hello aetox');
  assert.strictEqual(spy.mock.callCount(), 1);
  spy.mock.restore();
  assert.strictEqual(target.greet('aetox'), 'hello aetox');
});

test.skip('a skipped test', () => {
  throw new Error('this body must not run');
});

test.todo('a test somebody still owes');
