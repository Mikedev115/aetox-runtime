  // --------------------------------------------------------------- fs.watch
  // Node's watcher over a real one: `N.watchStart` opens an OS directory-change
  // handle (ReadDirectoryChangesW on Windows; see native.rs for the scan it
  // falls back to elsewhere) and every change arrives on the socket queue as
  // (id, 'watch', 'change\0src/App.svelte'). Nothing in this file polls — which
  // matters, because Vite's chokidar opens one watcher per directory, and a
  // stat scan per watcher per tick is how a dev server comes to hold a core at
  // idle.
  //
  // A watch is registered in the host's live count like a socket, so an open
  // watcher keeps the job alive — that is Node's `persistent: true`, and
  // `unref()` is the switch off.
  function FSWatcher(id, target) {
    EventEmitter.call(this);
    this._id = id;
    this._target = target;
    this._closed = false;
    this._refd = true;
  }
  Object.setPrototypeOf(FSWatcher.prototype, EventEmitter.prototype);
  FSWatcher.prototype.constructor = FSWatcher;

  FSWatcher.prototype._ev = function (data) {
    var i = data.indexOf('\u0000');
    var kind = i < 0 ? data : data.slice(0, i);
    var name = i < 0 ? '' : data.slice(i + 1);
    if (kind === 'error') {
      this.emit('error', new Error(name));
      return;
    }
    if (kind === 'close') {
      this._closed = true;
      delete netTable().watches[this._id];
      this.emit('close');
      return;
    }
    // 'change' for a write, 'rename' for a creation, deletion or rename —
    // Node's two event names, and chokidar branches on exactly this. The
    // listener takes (eventType, filename), so the event name is passed twice:
    // once as the event it listens for, once as its first argument.
    this.emit(kind, kind, name);
  };

  FSWatcher.prototype.close = function () {
    if (this._closed) return;
    this._closed = true;
    delete netTable().watches[this._id];
    N.watchStop(this._id);
    if (this._refd) {
      this._refd = false;
      N.watchRef(this._id, false);
    }
    this.emit('close');
  };
  FSWatcher.prototype.ref = function () {
    if (!this._closed && !this._refd) {
      this._refd = true;
      N.watchRef(this._id, true);
    }
    return this;
  };
  FSWatcher.prototype.unref = function () {
    if (!this._closed && this._refd) {
      this._refd = false;
      N.watchRef(this._id, false);
    }
    return this;
  };

  fs.watch = function (filename, opts, listener) {
    if (typeof opts === 'function') {
      listener = opts;
      opts = {};
    }
    opts = opts || {};
    var p = toPath(filename);
    var id = N.watchStart(p, !!(opts.recursive && opts.recursive !== 'false'));
    var w = new FSWatcher(id, p);
    netTable().watches[id] = w;
    if (typeof listener === 'function') {
      w.on('change', listener);
      w.on('rename', listener);
    }
    return w;
  };

  // `watchFile` is the polling form, and Node's own default interval is 5007 ms
  // — chokidar passes its own when `usePolling` is set and never otherwise.
  var polled = Object.create(null);
  fs.watchFile = function (filename, opts, listener) {
    if (typeof opts === 'function') {
      listener = opts;
      opts = {};
    }
    if (typeof listener !== 'function') {
      throw new TypeError('The "listener" argument must be of type function');
    }
    opts = opts || {};
    var p = toPath(filename);
    var entry = polled[p];
    if (!entry) {
      entry = polled[p] = { listeners: [], prev: statOrNull(p), interval: 0, timer: null };
    }
    entry.listeners.push(listener);
    var interval = Number(opts.interval) > 0 ? Number(opts.interval) : 5007;
    if (entry.timer && entry.interval !== interval) {
      clearInterval(entry.timer);
      entry.timer = null;
    }
    if (!entry.timer) {
      entry.interval = interval;
      entry.timer = setInterval(function () {
        var cur = statOrNull(p);
        var prev = entry.prev;
        var same =
          (cur === null && prev === null) ||
          (cur !== null &&
            prev !== null &&
            cur.mtimeMs === prev.mtimeMs &&
            cur.size === prev.size);
        if (same) return;
        entry.prev = cur;
        var ls = entry.listeners.slice();
        for (var i = 0; i < ls.length; i++) ls[i](cur, prev);
      }, interval);
    }
  };
  function statOrNull(p) {
    try {
      return fs.statSync(p);
    } catch (e) {
      return null;
    }
  }
  fs.unwatchFile = function (filename, listener) {
    var p = toPath(filename);
    var entry = polled[p];
    if (!entry) return;
    if (typeof listener === 'function') {
      var keep = [];
      for (var i = 0; i < entry.listeners.length; i++) {
        if (entry.listeners[i] !== listener) keep.push(entry.listeners[i]);
      }
      entry.listeners = keep;
    } else {
      entry.listeners = [];
    }
    if (!entry.listeners.length) {
      clearInterval(entry.timer);
      delete polled[p];
    }
  };

  // nodecompat.js is a second script with its own scope, so the prelude's
  // `unsupportedFn` is not visible here; this is the same shape.
  // AETOX-RT-CORE §2.4: an API this runtime does not have names itself, carries
  // a code a screen branches on, and says what to do instead. Every stub goes
  // through here, so all of them answer the same shape — the app reads the
  // code, never the sentence.
  function unsupportedError(what, code) {
    var e = new Error(
      'AetoxUnsupported: ' + what + ' is not available in this runtime; run with node: node <entry>'
    );
    e.code = code || 'unimplemented:' + what;
    return e;
  }

  function unsupportedFn(what) {
    return function () {
      throw new Error('AetoxUnsupported: ' + what + ' is not implemented');
    };
  }
  // The promises API names this runtime has no fd for. Present so
  // `import { open } from 'node:fs/promises'` resolves; they throw on use.
  var FSP_UNSUPPORTED = [
    'open', 'opendir', 'mkdtemp', 'readlink', 'symlink', 'chmod', 'chown',
    'lchown', 'lchmod', 'utimes', 'lutimes', 'truncate', 'rmdir', 'cp', 'watch',
    'link', 'statfs', 'readv', 'writev', 'openAsBlob',
  ];
  var fsPromises = {
    readFile: promisifyCb(fs.readFile),
    writeFile: promisifyCb(fs.writeFile),
    appendFile: promisifyCb(fs.appendFile),
    readdir: promisifyCb(fs.readdir),
    stat: promisifyCb(fs.stat),
    lstat: promisifyCb(fs.lstat),
    mkdir: promisifyCb(fs.mkdir),
    rm: promisifyCb(fs.rm),
    unlink: promisifyCb(fs.unlink),
    rename: promisifyCb(fs.rename),
    copyFile: promisifyCb(fs.copyFile),
    access: promisifyCb(fs.access),
    realpath: promisifyCb(fs.realpath),
    constants: fs.constants,
  };
  FSP_UNSUPPORTED.forEach(function (k) {
    if (fsPromises[k] === undefined) fsPromises[k] = unsupportedFn('fs.promises.' + k);
  });
  fs.promises = fsPromises;

