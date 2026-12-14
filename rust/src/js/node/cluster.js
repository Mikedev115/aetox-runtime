  // ---------------------------------------------------------------- cluster
  // `cluster` on top of worker_threads. A fork is a worker thread running the
  // same entry with `workerData.__aetoxCluster` set, and every worker binds
  // the same port because the process keeps one listening socket for it
  // (`netSharePorts` hands the accept loop the shared listener).
  //
  // One honest difference from Node: these workers are threads of one process,
  // so `process.pid` is the same in all of them. Node's cluster forks
  // processes, which is why its pids differ; `cluster.worker.id` is the
  // identity that is unique here, and it is the one a fork is addressed by.
  var clusterBuilt = null;
  function clusterModule() {
    if (clusterBuilt === null) built('cluster', (clusterBuilt = makeCluster()));
    return clusterBuilt;
  }
  function makeCluster() {
    var wt = workerThreadsModule();
    var data = G.__aetoxWorkerData;
    var isWorker = !wt.isMainThread && !!data && data.__aetoxCluster === true;
    var settings = { exec: null, args: [], execArgv: [] };
    var workers = Object.create(null);
    var nextId = 1;
    var cluster = new EventEmitter();
    cluster.isPrimary = !isWorker;
    cluster.isMaster = !isWorker;
    cluster.isWorker = isWorker;
    cluster.settings = settings;
    cluster.workers = workers;
    cluster.worker = null;

    if (isWorker) {
      cluster.worker = {
        id: data.id,
        process: G.process,
        send: function (msg) {
          wt.parentPort.postMessage(msg);
          return true;
        },
        disconnect: function () {
          wt.parentPort.close();
        },
        kill: function () {},
        isDead: function () {
          return false;
        },
        isConnected: function () {
          return true;
        },
      };
      // Every worker listens on the same port; the process owns the socket.
      N.netSharePorts(true);
      var net = G.__aetoxBuiltins.net;
      var proto = net.Server.prototype;
      var origListen = proto.listen;
      proto.listen = function () {
        var self = this;
        if (!self.__aetoxClusterHooked) {
          self.__aetoxClusterHooked = true;
          self.once('listening', function () {
            var a = self.address();
            wt.parentPort.postMessage({
              __aetoxCluster: true,
              ev: 'listening',
              address: a ? { address: a.address, port: a.port } : null,
            });
          });
        }
        return origListen.apply(this, arguments);
      };
    }

    cluster.fork = function () {
      var id = nextId++;
      var exec = settings.exec || G.process.argv[1];
      var w = new wt.Worker(exec, {
        workerData: { __aetoxCluster: true, id: id },
      });
      w.id = id;
      // The shape `cluster.workers[id]` has in Node: a handle you send to,
      // disconnect and kill, not the raw thread handle.
      w.send = function (msg) {
        w.postMessage(msg);
        return true;
      };
      w.kill = function () {
        w.terminate();
      };
      w.disconnect = function () {
        w.postMessage({ __aetoxCluster: true, ev: 'disconnect' });
      };
      w.isDead = function () {
        return w._exited;
      };
      w.isConnected = function () {
        return !w._exited;
      };
      workers[id] = w;
      cluster.emit('fork', w);
      G.setImmediate(function () {
        cluster.emit('online', w);
      });
      w.on('message', function (msg) {
        if (msg && msg.__aetoxCluster === true) {
          if (msg.ev === 'listening') cluster.emit('listening', w, msg.address);
          return;
        }
        cluster.emit('message', w, msg);
      });
      w.on('error', function (err) {
        if (cluster.listenerCount('error') > 0) cluster.emit('error', err, w);
      });
      w.on('exit', function (code, signal) {
        delete workers[id];
        cluster.emit('exit', w, code, signal);
      });
      return w;
    };

    cluster.setupPrimary = function (opts) {
      if (opts) {
        if (opts.exec) settings.exec = opts.exec;
        if (opts.args) settings.args = opts.args;
        if (opts.execArgv) settings.execArgv = opts.execArgv;
      }
      return settings;
    };
    cluster.setupMaster = cluster.setupPrimary;

    cluster.disconnect = function (cb) {
      var list = Object.keys(workers).map(function (k) {
        return workers[k];
      });
      var left = list.length;
      if (left === 0) {
        if (cb) G.setImmediate(cb);
        return;
      }
      list.forEach(function (w) {
        w.once('exit', function () {
          left -= 1;
          if (left === 0 && cb) cb();
        });
        w.terminate();
      });
    };

    return cluster;
  }

