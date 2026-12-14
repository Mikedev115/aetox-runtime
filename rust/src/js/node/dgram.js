  // ------------------------------------------------------------- dgram
  // One `UdpSocket` per socket, read by a native thread that pushes
  // `listening` (`addr\0port`), `message` (`addr\0port\0payload`) and `close`
  // onto the net queue. The payload is the last field, so a datagram carrying
  // a zero byte is still whole; the two fields before it never contain one.
  var dgramBuilt = null;
  function dgramModule() {
    if (dgramBuilt === null) built('dgram', (dgramBuilt = makeDgram()));
    return dgramBuilt;
  }

  function makeDgram() {
    var t = netTable();

    function familyOf(addr) {
      return String(addr).indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
    }
    function dgramError(code, msg) {
      var e = new Error(msg);
      e.code = code;
      return e;
    }
    // The callback of `send` is Node's: one Error, never thrown, because a
    // failed send is not a failed program.
    function callSend(cb, err) {
      if (typeof cb === 'function') queueMicrotask(function () { cb(err || null); });
    }

    function Socket(type, listener) {
      EventEmitter.call(this);
      this.type = type === 'udp6' ? 'udp6' : 'udp4';
      this._id = 0;
      this._bound = false;
      this._address = null;
      this._closeEmitted = false;
      this._recvBufferSize = 65536;
      if (typeof listener === 'function') this.on('message', listener);
    }
    inherits(Socket, EventEmitter);

    // No binding until asked or until the first send: Node does the same, and
    // it is what lets one socket be created for a port that is only known later.
    Socket.prototype.bind = function (a, b, c) {
      var port = 0;
      var address = this.type === 'udp6' ? '::' : '0.0.0.0';
      var cb = null;
      if (a && typeof a === 'object') {
        port = a.port || 0;
        address = a.address || address;
        if (typeof b === 'function') cb = b;
      } else if (typeof a === 'function') {
        cb = a;
      } else {
        port = Number(a) || 0;
        if (typeof b === 'string') address = b;
        else if (typeof b === 'function') cb = b;
        if (typeof c === 'function') cb = c;
      }
      if (this._id) return this;
      if (cb) this.once('listening', cb);
      this._id = N.dgramBind(String(address), port);
      t.udp[this._id] = this;
      return this;
    };

    Socket.prototype._ensureBound = function () {
      if (!this._id) this.bind(0);
    };

    Socket.prototype.send = function (msg) {
      var args = Array.prototype.slice.call(arguments);
      var offset = 0;
      var length = -1;
      var i = 1;
      // `send(msg, offset, length, port, ...)` and `send(msg, port, address)`
      // are told apart the way Node does: only the offset form has a number in
      // the third slot, because an address there is a string or a callback.
      if (args.length > 3 && typeof args[1] === 'number' && typeof args[2] === 'number') {
        offset = args[1];
        length = args[2];
        i = 3;
      }
      var port = args[i];
      var address = args[i + 1];
      var cb = args[i + 2];
      if (typeof address === 'function') {
        cb = address;
        address = null;
      }
      if (typeof port === 'function') {
        cb = port;
        port = 0;
      }
      address = address || (this._address ? this._address.address : '127.0.0.1');
      var bytes = toBytesOf(msg, 'utf8');
      if (length >= 0) bytes = bytes.subarray(offset, offset + length);
      else if (offset) bytes = bytes.subarray(offset);
      this._ensureBound();
      if (!this._id) {
        callSend(cb, dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'socket is not bound'));
        return;
      }
      var err = null;
      try {
        var r = N.dgramSend(this._id, String(address), Number(port) || 0, b2s(bytes));
        if (r) err = dgramError('ERR_SOCKET_DGRAM_SEND', r);
      } catch (e) {
        err = e;
      }
      callSend(cb, err);
    };

    Socket.prototype.close = function (cb) {
      if (typeof cb === 'function') this.once('close', cb);
      if (!this._id) {
        throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      }
      if (this._closeEmitted) return;
      N.dgramClose(this._id);
    };

    Socket.prototype.address = function () {
      if (!this._address) {
        throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      }
      return {
        address: this._address.address,
        family: this._address.family,
        port: this._address.port,
      };
    };

    // The options throw, like Node's: `setTTL` on a closed socket has no
    // socket to answer with.
    Socket.prototype.setBroadcast = function (on) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramBroadcast(this._id, !!on);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype.setTTL = function (ttl) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramTTL(this._id, Number(ttl) || 1);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype.addMembership = function (group) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramMembership(this._id, String(group), true);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype.dropMembership = function (group) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramMembership(this._id, String(group), false);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype._ne = function (kind, data) {
      if (kind === 'listening') {
        var i0 = data.indexOf('\0');
        var port = parseInt(data.slice(i0 + 1), 10) || 0;
        var addr = data.slice(0, i0);
        this._bound = true;
        this._address = {address: addr, family: familyOf(addr), port: port};
        this.emit('listening');
        return;
      }
      if (kind === 'message') {
        var i = data.indexOf('\0');
        var j = data.indexOf('\0', i + 1);
        var from = data.slice(0, i);
        var fromPort = parseInt(data.slice(i + 1, j), 10) || 0;
        var u8 = s2b(data.slice(j + 1));
        this.emit('message', netBuf(u8), {
          address: from,
          family: familyOf(from),
          port: fromPort,
          size: u8.length,
        });
        return;
      }
      if (kind === 'close') {
        if (this._closeEmitted) return;
        this._closeEmitted = true;
        this._bound = false;
        this._address = null;
        if (this._id && t.udp[this._id] === this) delete t.udp[this._id];
        this.emit('close');
        return;
      }
      if (kind === 'error') {
        var err = dgramError('ESOCKET', data);
        if (this.listenerCount ? this.listenerCount('error') : this.listeners('error').length) {
          this.emit('error', err);
        } else {
          throw err;
        }
        return;
      }
    };

    function createSocket(type, listener) {
      if (type && typeof type === 'object') {
        listener = type.listener;
        type = type.type || 'udp4';
      }
      return new Socket(type, listener);
    }

    return {
      Socket: Socket,
      createSocket: createSocket,
      _tables: t,
    };
  }

