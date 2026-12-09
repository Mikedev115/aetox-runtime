  // ------------------------------------------------- diagnostics_channel
  // A real registry, not a stub: the API is a fan-out of objects and costs
  // nothing when nothing subscribes, which is why `undici` can build its
  // channels at import time and never pay for them.
  var dcBuilt = null;
  function diagnosticsChannelModule() {
    if (dcBuilt === null) dcBuilt = makeDiagnosticsChannel();
    return dcBuilt;
  }
  function makeDiagnosticsChannel() {
    var channels = Object.create(null);
    function Channel(name) {
      this.name = name;
      this._subscribers = [];
    }
    Object.defineProperty(Channel.prototype, 'hasSubscribers', {
      get: function () {
        return this._subscribers.length > 0;
      },
    });
    Channel.prototype.subscribe = function (fn, ctx) {
      if (typeof fn !== 'function') throw new TypeError('The "fn" argument must be a function');
      this._subscribers.push({fn: fn, ctx: ctx});
    };
    Channel.prototype.unsubscribe = function (fn) {
      this._subscribers = this._subscribers.filter(function (s) {
        return s.fn !== fn;
      });
    };
    Channel.prototype.publish = function (message) {
      for (var i = 0; i < this._subscribers.length; i++) {
        var s = this._subscribers[i];
        s.fn.call(s.ctx, message);
      }
      return this._subscribers.length > 0;
    };
    Channel.prototype.bindStore = function () {};
    Channel.prototype.unbindStore = function () {};
    Channel.prototype.runStores = function (data, fn, thisArg) {
      return fn.apply(thisArg, arguments);
    };

    function channel(name) {
      var key = String(name);
      if (!channels[key]) channels[key] = new Channel(key);
      return channels[key];
    }
    function subscribe(name, fn, ctx) {
      channel(name).subscribe(fn, ctx);
    }
    function unsubscribe(name, fn) {
      channel(name).unsubscribe(fn);
    }
    function hasSubscribers(name) {
      var c = channels[String(name)];
      return !!c && c.hasSubscribers;
    }
    var kNoop = function () {};
    function tracingChannel(name) {
      return {
        start: channel(name + ':start'),
        end: channel(name + ':end'),
        asyncStart: channel(name + ':asyncStart'),
        asyncEnd: channel(name + ':asyncEnd'),
        error: channel(name + ':error'),
        traceSync: function (fn, ctx) {
          return fn.apply(ctx, Array.prototype.slice.call(arguments, 2));
        },
        traceCallback: function (fn, ctx) {
          return fn.apply(ctx, Array.prototype.slice.call(arguments, 2));
        },
        tracePromise: function (fn, ctx) {
          return fn.apply(ctx, Array.prototype.slice.call(arguments, 2));
        },
        hasSubscribers: false,
      };
    }
    return {
      Channel: Channel,
      channel: channel,
      subscribe: subscribe,
      unsubscribe: unsubscribe,
      hasSubscribers: hasSubscribers,
      tracingChannel: tracingChannel,
    };
  }

