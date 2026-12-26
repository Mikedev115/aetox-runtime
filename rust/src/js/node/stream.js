  // ---------------------------------------------------------------- stream
  // Node's own (`js/node-lib/`), run on first use and not at load: every job pays
  // for the prelude, and a program that never streams pays nothing here.
  var EE = EventEmitter;

  var streamBuilt = null;
  function streamModule() {
    if (streamBuilt === null) {
      streamBuilt = nodeRequire('stream');
      built('stream', streamBuilt);
    }
    return streamBuilt;
  }

