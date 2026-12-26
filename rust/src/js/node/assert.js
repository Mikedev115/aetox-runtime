  // ------------------------------------------------------------------ assert
  // Node's own (`js/node-lib/assert.js`), run on first use.
  function assertModule() {
    return nodeRequire('assert');
  }
  function isDeepStrictEqual(a, b) {
    return nodeRequire('internal/util/comparisons').isDeepStrictEqual(a, b);
  }

