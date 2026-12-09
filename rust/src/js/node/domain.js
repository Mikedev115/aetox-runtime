  // ------------------------------------------------------------------ domain
  // Node's long-deprecated error domain: an EventEmitter that a callback can be
  // run inside, so a throw anywhere in the run lands on the domain's 'error'
  // listener instead of the process. Deprecated since Node 4 and still shipped
  // because old express-era middleware and the `domain` usage inside some
  // socket libraries import it at load time.
  //
  // What is real here: the stack `domain.active` / `domain._stack` read, enter
  // and exit, run/bind/intercept routing a throw to the 'error' listener, and
  // the `members` list `add`/`remove` keep. What is not: Node also captures the
  // async resources a member creates (timers, sockets, requests) and re-enters
  // the domain around each callback. This runtime's timers and sockets run on
  // the host's queue, so a callback that is not called through `bind` is not
  // covered by the domain — the throw reaches the job's uncaught handler, which
  // is the same place a throw outside any domain goes.
  var domainStack = [];

  function domainActive() {
    return domainStack.length ? domainStack[domainStack.length - 1] : null;
  }

  function domainEnter(d) {
    domainStack.push(d);
    try {
      G.process.domain = d;
    } catch (e) {
      /* a guarded process must not make enter() throw */
    }
  }

  function domainExit(d) {
    var i = domainStack.lastIndexOf(d);
    if (i >= 0) domainStack.splice(i, 1);
    try {
      G.process.domain = domainActive();
    } catch (e) {
      /* see domainEnter */
    }
  }

  function Domain() {
    EE.call(this);
    this.members = [];
  }
  Object.setPrototypeOf(Domain.prototype, EE.prototype);
  Object.setPrototypeOf(Domain, EE);

  Domain.prototype.enter = function () {
    domainEnter(this);
    return this;
  };

  Domain.prototype.exit = function () {
    domainExit(this);
    return this;
  };

  // A member is an EventEmitter whose 'error' the domain should hear. Node
  // also takes over the emitter's 'error' listener; this asks it not to warn
  // about an unhandled error, which is what setMaxListeners(0) buys.
  Domain.prototype.add = function (emitter) {
    if (!emitter || this.members.indexOf(emitter) !== -1) return this;
    this.members.push(emitter);
    if (typeof emitter.setMaxListeners === 'function') {
      try {
        emitter.setMaxListeners(0);
      } catch (e) {
        /* an emitter that keeps its own limit is still a member */
      }
    }
    return this;
  };

  Domain.prototype.remove = function (emitter) {
    var i = this.members.indexOf(emitter);
    if (i >= 0) this.members.splice(i, 1);
    return this;
  };

  // The error a domain hears: 'error' listeners if it has any, and a throw when
  // it has none, so a domain with no handler behaves like no domain at all.
  Domain.prototype._errorHandler = function (er) {
    if (this.listenerCount('error') > 0) {
      this.emit('error', er);
      return undefined;
    }
    throw er;
  };

  // Node's `run` does not catch: it enters the domain, calls, and exits, so a
  // throw propagates exactly as it would outside. What a domain "catches" it
  // catches as the process's uncaught-exception handler, which is a hook this
  // runtime does not give a job. `intercept` and `bind` are where a domain
  // really does take an error here.
  Domain.prototype.run = function (fn) {
    if (typeof fn !== 'function') {
      throw new TypeError('The "fn" argument must be of type function');
    }
    domainEnter(this);
    try {
      return fn();
    } finally {
      domainExit(this);
    }
  };

  Domain.prototype.bind = function (callback) {
    if (typeof callback !== 'function') {
      throw new TypeError('The "callback" argument must be of type function');
    }
    var self = this;
    return function bound() {
      var args = arguments;
      var selfThis = this;
      return self.run(function () {
        return callback.apply(selfThis, args);
      });
    };
  };


  // A node-style callback whose error argument goes to the domain instead of
  // the caller: `fn(d.intercept(cb))` is what the old middleware did.
  Domain.prototype.intercept = function (callback) {
    if (typeof callback !== 'function') {
      throw new TypeError('The "callback" argument must be of type function');
    }
    var self = this;
    return function intercepted(err) {
      if (err) return self._errorHandler(err);
      // The error slot is consumed: what the wrapped callback sees is the
      // arguments after it, as in Node.
      return callback.apply(this, Array.prototype.slice.call(arguments, 1));
    };
  };

  // Node's dispose: drop every listener and leave the stack balanced.
  Domain.prototype.dispose = function () {
    this.removeAllListeners();
    domainExit(this);
    this.members.length = 0;
    return this;
  };

  var domainBuilt = null;
  function domainModule() {
    if (domainBuilt !== null) return domainBuilt;
    function create() {
      return new Domain();
    }
    var mod = {
      Domain: Domain,
      create: create,
      createDomain: create,
      // `active` is the innermost domain on the stack, and the setter moves the
      // top of the stack so `domain.active = d` inside a callback works.
      get active() {
        return domainActive();
      },
      set active(v) {
        if (domainStack.length) domainExit(domainStack[domainStack.length - 1]);
        if (v) domainEnter(v);
      },
      // Node exposes the stack array itself; a reader that walks it sees the
      // same objects `active` answers.
      get _stack() {
        return domainStack;
      },
    };
    domainBuilt = mod;
    return mod;
  }

  Object.defineProperty(G.__aetoxBuiltins, 'domain', {
    configurable: true,
    enumerable: true,
    get: domainModule,
  });
