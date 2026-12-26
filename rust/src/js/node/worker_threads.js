  // -------------------------------------------------------- worker_threads
  // One worker is one OS thread with its own V8 isolate (rust/src/worker.rs).
  // What is here is Node's surface on top of the bridge: values cross as
  // structured clones serialised by V8 on each side, and a MessagePort crosses
  // as its endpoint id, so a port can be transferred to another thread.
  //
  // The three hooks below are called by the host on the loop thread. They are
  // installed at load time, not when `worker_threads` is first required,
  // because a worker's `workerData` is deserialised before its script has had
  // a chance to require anything — and because the prelude snapshot carries
  // them into every isolate.
  var wtHooks = { portNew: null, deliver: null, event: null };
  var wtEarlyPorts = [];
  var wtEarlyEvents = [];
  G.__aetoxPortNew = function (id) {
    // A worker's own data may hold one, and that is read before its script has
    // asked for this module.
    if (wtHooks.portNew === null || wtBuiltFor !== (G.__aetoxWorkerInfo || null)) workerThreadsModule();
    if (wtHooks.portNew === null) {
      throw new Error('MessagePort is not available in this context');
    }
    return wtHooks.portNew(id);
  };
  G.__aetoxPortMessage = G.__aetoxTicked(function (id, value, ended) {
    if (wtHooks.deliver === null) {
      wtEarlyPorts.push([id, value, ended]);
      return;
    }
    wtHooks.deliver(id, value, ended);
  });
  G.__aetoxWorkerEvent = G.__aetoxTicked(function (id, kind, payload) {
    if (wtHooks.event === null) {
      wtEarlyEvents.push([id, kind, payload]);
      return;
    }
    wtHooks.event(id, kind, payload);
  });

  var wtBuilt = null;
  // The prelude is snapshotted once, in an isolate that is not a worker, so the
  // module it builds there has `parentPort = null` for good. A worker asks after
  // `install_worker_globals` has set `__aetoxWorkerInfo`, and must get its own.
  var wtBuiltFor;
  function workerThreadsModule() {
    var info = G.__aetoxWorkerInfo || null;
    if (wtBuilt === null || wtBuiltFor !== info) {
      wtBuilt = makeWorkerThreads();
      wtBuiltFor = info;
      // Each worker builds its own module, so the patches run on each one —
      // not only on the instance the main thread made first.
      built('worker_threads', wtBuilt);
    }
    return wtBuilt;
  }
  function makeWorkerThreads() {
    var info = G.__aetoxWorkerInfo || null;
    var isMain = info === null;
    var ports = new Map();
    var handles = new Map();
    var untransferable = new WeakSet();
    var envData = Object.create(null);

    // ---- MessagePort -----------------------------------------------------
    // One end of a channel. Its endpoint lives in the host's registry, keyed
    // by id, so the same port can be handed to another thread by number.
    function MessagePort(id) {
      EventEmitter.call(this);
      this._id = id;
      this._started = false;
      this._closed = false;
      this._queue = [];
      Object.defineProperty(this, '__aetoxPortId', {
        value: id,
        enumerable: false,
        writable: false,
        configurable: false,
      });
      ports.set(id, this);
    }
    Object.setPrototypeOf(MessagePort.prototype, EventEmitter.prototype);
    MessagePort.prototype.constructor = MessagePort;

    MessagePort.prototype.on = function (type, fn) {
      EventEmitter.prototype.addListener.call(this, type, fn);
      if (type === 'message') this.start();
      return this;
    };
    MessagePort.prototype.addListener = MessagePort.prototype.on;

    // Node's rule: a port delivers nothing until it is started, and attaching
    // a 'message' listener starts it.
    MessagePort.prototype.start = function () {
      if (this._started || this._closed) return;
      this._started = true;
      this.ref();
      var q = this._queue;
      this._queue = [];
      for (var i = 0; i < q.length; i++) this.emit('message', q[i]);
    };

    MessagePort.prototype.close = function () {
      if (this._closed) return;
      this._closed = true;
      ports.delete(this._id);
      if (this._id === 0) N.parentPortRef(false);
      else N.portClose(this._id);
      this._bye();
    };
    // The other end has closed, and this one with it.
    MessagePort.prototype._end = function () {
      if (this._closed) return;
      this._closed = true;
      ports.delete(this._id);
      this._bye();
    };
    MessagePort.prototype._bye = function () {
      var self = this;
      G.process.nextTick(function () {
        self.emit('close');
      });
    };

    MessagePort.prototype.postMessage = function (value, transferList) {
      if (this._closed) return;
      if (transferList && !Array.isArray(transferList) && Array.isArray(transferList.transfer)) transferList = transferList.transfer;
      var list = checkTransfers(transferList);
      if (this._id === 0) N.parentPortPost(value, list);
      else N.portPost(this._id, value, list);
      detachTransfers(list);
    };

    MessagePort.prototype._keep = function (on) {
      if (this._closed) return;
      this._refd = on;
      if (this._id === 0) N.parentPortRef(on);
      else N.portRef(this._id, on);
    };
    MessagePort.prototype.ref = function () {
      this._keep(true);
    };
    MessagePort.prototype.unref = function () {
      this._keep(false);
    };
    MessagePort.prototype.hasRef = function () {
      return !!this._refd;
    };
    // The browser's way to listen: the message comes inside an event.
    Object.defineProperty(MessagePort.prototype, 'onmessage', {
      configurable: true,
      get: function () {
        return this._onmessage || null;
      },
      set: function (fn) {
        if (this._heard) this.removeListener('message', this._heard);
        this._onmessage = this._heard = null;
        if (typeof fn !== 'function') return;
        var self = this;
        this._onmessage = fn;
        this._heard = function (data) {
          fn.call(self, G.MessageEvent ? new G.MessageEvent('message', { data: data }) : { data: data, target: self });
        };
        this.on('message', this._heard);
      },
    });

    // Called by the host for a message that reached this endpoint.
    MessagePort.prototype._deliver = function (value) {
      if (this._closed) return;
      if (!this._started) {
        this._queue.push(value);
        return;
      }
      this.emit('message', value);
    };

    function checkTransfers(list) {
      if (list === undefined || list === null) return [];
      if (!Array.isArray(list)) {
        throw new TypeError('The "transferList" argument must be an instance of Array');
      }
      for (var i = 0; i < list.length; i++) {
        var t = list[i];
        if (t instanceof MessagePort) {
          if (t._closed) throw new Error('MessagePort is closed');
          if (untransferable.has(t)) {
            throw new Error('MessagePort is marked as untransferable');
          }
        }
      }
      return list;
    }

    // A transferred port leaves this thread: its wrapper goes, and this job
    // stops draining the endpoint. The bytes were already serialised.
    function detachTransfers(list) {
      for (var i = 0; i < list.length; i++) {
        var t = list[i];
        if (t instanceof MessagePort) {
          t._closed = true;
          ports.delete(t._id);
          if (t._id === 0) N.parentPortRef(false);
          else N.portRelease(t._id);
        }
      }
    }

    function MessageChannel() {
      this.port1 = new MessagePort(N.portNew());
      this.port2 = new MessagePort(N.portNew(this.port1._id));
    }

    // ---- Worker ----------------------------------------------------------
    function Worker(filename, options) {
      if (!(this instanceof Worker)) {
        throw new TypeError("Class constructor Worker cannot be invoked without 'new'");
      }
      EventEmitter.call(this);
      options = options || {};
      var file = options.eval ? evalFile(this, String(filename)) : workerFile(filename);
      var list = checkTransfers(options.transferList);
      var res = JSON.parse(N.workerNew(file, options.workerData, options.name || '', list));
      this.threadId = res.threadId;
      this._id = res.id;
      this._exited = false;
      this._refd = true;
      handles.set(this._id, this);
      detachTransfers(list);
    }
    // A worker starts from a file, so its text becomes one until it has ended.
    var evals = 0;
    function evalFile(w, text) {
      var fs = G.__aetoxBuiltins.fs;
      var dir = G.__nodePath.join(G.process.cwd(), '.aetox-rt', 'tmp', 'worker');
      fs.mkdirSync(dir, { recursive: true });
      var f = G.__nodePath.join(dir, G.process.pid + '-' + Date.now() + '-' + ++evals + '.cjs');
      fs.writeFileSync(f, text);
      w.once('exit', function () {
        fs.rmSync(f, { force: true });
      });
      return f;
    }
    Object.setPrototypeOf(Worker.prototype, EventEmitter.prototype);
    Worker.prototype.constructor = Worker;

    Worker.prototype.postMessage = function (value, transferList) {
      if (this._exited) throw new Error('Worker is not running');
      var list = checkTransfers(transferList);
      N.workerPost(this._id, value, list);
      detachTransfers(list);
    };

    Worker.prototype.terminate = function () {
      var self = this;
      if (this._exited) return Promise.resolve(0);
      return new Promise(function (resolve) {
        self.once('exit', function (code) {
          resolve(code);
        });
        N.workerTerminate(self._id);
      });
    };

    Worker.prototype.ref = function () {
      this._refd = true;
      N.workerRef(this._id, true);
      return this;
    };
    Worker.prototype.unref = function () {
      this._refd = false;
      N.workerRef(this._id, false);
      return this;
    };
    Worker.prototype.hasRef = function () {
      return this._refd;
    };

    // `new Worker(new URL('./w.mjs', import.meta.url))` and `new Worker('./w.js')`:
    // a file URL is a path, a relative path is relative to the process's cwd,
    // which is where Node resolves it too.
    function workerFile(f) {
      if (
        f &&
        typeof f === 'object' &&
        typeof f.protocol === 'string' &&
        typeof f.href === 'string'
      ) {
        if (f.protocol !== 'file:') {
          throw new TypeError('The URL must be of scheme file');
        }
        return G.__nodeUrl.fileURLToPath(f);
      }
      var p = String(f);
      if (G.__nodePath.isAbsolute(p)) return p;
      return G.__nodePath.resolve(G.process.cwd(), p);
    }

    // ---- what the host calls --------------------------------------------
    wtHooks.portNew = function (id) {
      var p = ports.get(id);
      if (p) return p;
      // A port transferred in from another thread: this job starts draining
      // its endpoint now.
      N.portAdopt(id);
      return new MessagePort(id);
    };
    wtHooks.deliver = function (id, value, ended) {
      var p = ports.get(id);
      if (!p) return;
      if (ended) p._end();
      else p._deliver(value);
    };
    wtHooks.event = function (id, kind, payload) {
      var w = handles.get(id);
      if (!w) return;
      if (kind === 'online') {
        w.emit('online');
      } else if (kind === 'message') {
        w.emit('message', payload);
      } else if (kind === 'error') {
        // The worker's own error object cannot cross a thread boundary, so
        // what arrives is its message; the event carries an Error built from
        // it, which is what a listener reads `.message` off.
        w._errored = true;
        var err = new Error(payload);
        err.stack = 'Error: ' + payload;
        w.emit('error', err);
      } else if (kind === 'exit') {
        w._exited = true;
        w.emit('exit', payload);
        handles.delete(id);
      }
    };

    var parentPort = null;
    if (!isMain) parentPort = new MessagePort(0);

    // Anything the host delivered before this module was built.
    var early = wtEarlyPorts;
    wtEarlyPorts = [];
    for (var i = 0; i < early.length; i++) wtHooks.deliver(early[i][0], early[i][1], early[i][2]);
    var earlyEv = wtEarlyEvents;
    wtEarlyEvents = [];
    for (var j = 0; j < earlyEv.length; j++) {
      wtHooks.event(earlyEv[j][0], earlyEv[j][1], earlyEv[j][2]);
    }

    function receiveMessageOnPort(port) {
      if (!(port instanceof MessagePort)) {
        throw new TypeError('The "port" argument must be a MessagePort');
      }
      if (port._queue.length > 0) return { message: port._queue.shift() };
      return N.portReceive(port._id);
    }

    function BroadcastChannel() {
      throw unsupportedError(
        'node:worker_threads#BroadcastChannel',
        'unimplemented:node:worker_threads#BroadcastChannel'
      );
    }

    return {
      isMainThread: isMain,
      threadId: isMain ? 0 : info.threadId,
      // Node's thread name for the main thread is the empty string, and a
      // worker of this runtime is never an internal one.
      threadName: '',
      isInternalThread: false,
      get workerData() {
        return isMain ? undefined : G.__aetoxWorkerData;
      },
      parentPort: parentPort,
      resourceLimits: {},
      SHARE_ENV: Symbol.for('nodejs.worker_threads.SHARE_ENV'),
      Worker: Worker,
      MessagePort: MessagePort,
      MessageChannel: MessageChannel,
      BroadcastChannel: BroadcastChannel,
      receiveMessageOnPort: receiveMessageOnPort,
      markAsUntransferable: function (o) {
        untransferable.add(o);
      },
      markAsUncloneable: function () {},
      isMarkedAsUntransferable: function (o) {
        return untransferable.has(o);
      },
      // A vm context here is another context in the same isolate, so the port
      // is already usable there: the object that comes back is the port.
      moveMessagePortToContext: function (port) {
        return port;
      },
      setEnvironmentData: function (key, value) {
        envData[String(key)] = value;
      },
      getEnvironmentData: function (key) {
        return envData[String(key)];
      },
      getHeapSnapshot: function () {
        throw new Error('AetoxUnsupported: worker heap snapshots are not implemented');
      },
    };
  }

