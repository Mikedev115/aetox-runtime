  // ------------------------------------------ web names over what is here
  (function () {
    function given(name, value) {
      if (G[name] === undefined) Object.defineProperty(G, name, { value: value, writable: true, configurable: true });
    }
    class MessageEvent extends G.Event {
      constructor(type, init) {
        super(type, init);
        init = init || {};
        this.data = init.data === undefined ? null : init.data;
        this.origin = init.origin || '';
        this.lastEventId = init.lastEventId || '';
        this.source = init.source || null;
        this.ports = init.ports || [];
      }
    }
    given('MessageEvent', MessageEvent);

    // One job's channels: a message goes to every other open one of its name, a
    // turn later and as a copy. A worker is another job and is not reached.
    var open = [];
    class BroadcastChannel extends G.EventTarget {
      constructor(name) {
        if (arguments.length === 0) throw new TypeError('The "name" argument must be specified');
        super();
        Object.defineProperty(this, 'name', { value: String(name), enumerable: true });
        this.onmessage = null;
        this.onmessageerror = null;
        open.push(this);
      }
      postMessage(data) {
        if (open.indexOf(this) < 0) throw new G.DOMException('BroadcastChannel is closed.', 'InvalidStateError');
        var from = this;
        var copy = G.structuredClone(data);
        open.forEach(function (to) {
          if (to === from || to.name !== from.name) return;
          G.setTimeout(function () {
            if (open.indexOf(to) < 0) return;
            // The page's own class where there is one, or its listeners refuse it.
            var e = new G.MessageEvent('message', { data: G.structuredClone(copy) });
            if (typeof to.onmessage === 'function') to.onmessage(e);
            to.dispatchEvent(e instanceof G.Event ? e : new MessageEvent('message', { data: copy }));
          }, 0);
        });
      }
      close() {
        open = open.filter(function (c) {
          return c !== this;
        }, this);
      }
      ref() {
        return this;
      }
      unref() {
        return this;
      }
    }
    given('BroadcastChannel', BroadcastChannel);

    // ---- User Timing
    var performance = G.performance;
    var entries = [];
    class PerformanceEntry {
      constructor(name, entryType, startTime, duration, detail) {
        this.name = String(name);
        this.entryType = entryType;
        this.startTime = startTime;
        this.duration = duration;
        if (entryType === 'mark' || entryType === 'measure') this.detail = detail === undefined ? null : G.structuredClone(detail);
      }
      toJSON() {
        return Object.assign({}, this);
      }
    }
    class PerformanceMark extends PerformanceEntry {
      constructor(name, opts) {
        super(name, 'mark', opts && opts.startTime !== undefined ? opts.startTime : performance.now(), 0, opts && opts.detail);
      }
    }
    class PerformanceMeasure extends PerformanceEntry {}
    given('PerformanceEntry', PerformanceEntry);
    given('PerformanceMark', PerformanceMark);
    given('PerformanceMeasure', PerformanceMeasure);
    Object.assign(G.__aetoxBuiltins.perf_hooks || {}, { PerformanceEntry: PerformanceEntry, PerformanceMark: PerformanceMark, PerformanceMeasure: PerformanceMeasure });
    function when(at, def) {
      if (at === undefined) return def;
      if (typeof at === 'number') return at;
      var hit = entries.filter(function (e) {
        return e.entryType === 'mark' && e.name === String(at);
      }).pop();
      if (!hit) throw new G.DOMException('The "' + at + '" performance mark has not been set', 'SyntaxError');
      return hit.startTime;
    }
    performance.mark = function (name, opts) {
      var m = new PerformanceMark(name, opts);
      entries.push(m);
      return m;
    };
    performance.measure = function (name, a, b) {
      var o = a !== null && typeof a === 'object' ? a : { start: a, end: b };
      var end = o.end !== undefined ? when(o.end) : o.start !== undefined && o.duration !== undefined ? when(o.start) + o.duration : performance.now();
      var start = o.start !== undefined ? when(o.start) : o.duration !== undefined ? end - o.duration : 0;
      var m = new PerformanceMeasure(name, 'measure', start, end - start, o.detail);
      entries.push(m);
      return m;
    };
    function select(test) {
      return entries.filter(test).sort(function (a, b) {
        return a.startTime - b.startTime;
      });
    }
    performance.getEntries = function () {
      return select(function () {
        return true;
      });
    };
    performance.getEntriesByName = function (name, type) {
      return select(function (e) {
        return e.name === name && (type === undefined || e.entryType === type);
      });
    };
    performance.getEntriesByType = function (type) {
      return select(function (e) {
        return e.entryType === type;
      });
    };
    [['clearMarks', 'mark'], ['clearMeasures', 'measure']].forEach(function (p) {
      performance[p[0]] = function (name) {
        entries = entries.filter(function (e) {
          return e.entryType !== p[1] || (name !== undefined && e.name !== name);
        });
      };
    });
  })();

