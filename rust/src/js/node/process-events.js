  // -------------------------------------------------------- process as emitter
  // `process` is an emitter. Its own methods answer the guarded object, so that
  // `process.on(...) === process` holds.
  EventEmitter.init.call(processObj);
  processObj._maxListeners = undefined;
  [
    'on', 'once', 'off', 'emit', 'addListener', 'removeListener', 'removeAllListeners', 'prependListener',
    'prependOnceListener', 'listeners', 'rawListeners', 'listenerCount', 'eventNames', 'setMaxListeners', 'getMaxListeners',
  ].forEach(function (name) {
    var method = EventEmitter.prototype[name];
    processObj[name] = function () {
      var r = method.apply(processObj, arguments);
      return r === processObj ? G.process : r;
    };
  });

  // The end of a program: `beforeExit` while there is nothing left to do, which
  // may make more, then `exit`, once, with the status it ends with.
  var ended = false;
  function sayExit(code) {
    if (ended) return;
    ended = true;
    if (processObj.listenerCount('exit') > 0) processObj.emit('exit', code);
  }
  var leave = processObj.exit;
  processObj.exit = function (code) {
    if (!ended) {
      if (code !== undefined) processObj.exitCode = code;
      sayExit(processObj.exitCode || 0);
      // A listener may have the last word.
      return leave(processObj.exitCode);
    }
    return leave(code);
  };
  // The host asks when the loop is empty (module.rs). True: look again.
  // `again`: nothing came of the last time.
  G.__aetoxProcessEnd = function (again) {
    if (ended) return false;
    if (!again && processObj.listenerCount('beforeExit') > 0) {
      processObj.emit('beforeExit', processObj.exitCode || 0);
      return true;
    }
    sayExit(processObj.exitCode || 0);
    return false;
  };
