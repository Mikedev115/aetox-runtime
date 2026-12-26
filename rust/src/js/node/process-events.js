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

  // Whether the program listens for an error nobody took (no arguments), or tells it.
  G.__aetoxUncaught = function (e, origin, tell) {
    if (processObj.listenerCount('uncaughtException') === 0) return false;
    if (tell) {
      processObj.emit('uncaughtExceptionMonitor', e, origin);
      processObj.emit('uncaughtException', e, origin);
    }
    return true;
  };
  // A rejection nobody took, asked by the host once the promises have settled. True:
  // the program had an ear for it, and it is not the job's failure.
  G.__aetoxRejected = function (reason, promise) {
    if (processObj.listenerCount('unhandledRejection') > 0) {
      processObj.emit('unhandledRejection', reason, promise);
      return true;
    }
    return G.__aetoxUncaught(reason, 'unhandledRejection', true);
  };

  // `process.emitWarning(warning, type | options, code)`: said on stderr, and to who
  // listens for 'warning'.
  processObj.emitWarning = function emitWarning(warning, type, code) {
    var codes = nodeErrorsModule().codes;
    var detail;
    if (type !== null && typeof type === 'object') {
      detail = typeof type.detail === 'string' ? type.detail : undefined;
      code = type.code;
      type = type.type;
    } else if (typeof type === 'function') type = undefined;
    if (type !== undefined && typeof type !== 'string') throw new codes.ERR_INVALID_ARG_TYPE('type', 'string', type);
    if (typeof code === 'function') code = undefined;
    if (code !== undefined && typeof code !== 'string') throw new codes.ERR_INVALID_ARG_TYPE('code', 'string', code);
    if (typeof warning === 'string') {
      warning = new Error(warning);
      warning.name = String(type || 'Warning');
      if (code !== undefined) warning.code = code;
      if (detail !== undefined) warning.detail = detail;
    } else if (!(warning instanceof Error)) {
      throw new codes.ERR_INVALID_ARG_TYPE('warning', ['Error', 'string'], warning);
    }
    if (warning.name === 'DeprecationWarning' && processObj.noDeprecation) return;
    processObj.nextTick(function () {
      N.eprint('(node:' + processObj.pid + ') ' + (warning.code ? '[' + warning.code + '] ' : '') + warning.name + ': ' + warning.message +
        (typeof warning.detail === 'string' ? '\n' + warning.detail : ''));
      processObj.emit('warning', warning);
    });
  };
