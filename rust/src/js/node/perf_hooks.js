  // ------------------------------------------------------------- perf_hooks
  // The clock here is the host's monotonic one, the same `N.perf` that
  // process.hrtime reads, so a mark and a measure agree with the timing lines
  // the host prints. Observers are accepted and never called: nothing in this
  // runtime emits entries, and a package that installs one while loading (vite
  // does) only needs the constructor to exist.
  function PerformanceEntry() {
    throw new Error('PerformanceEntry cannot be constructed');
  }
  function PerformanceObserver(cb) {
    this._cb = cb;
  }
  PerformanceObserver.prototype.observe = function () {
    return this;
  };
  PerformanceObserver.prototype.disconnect = function () {
    return this;
  };
  PerformanceObserver.prototype.takeRecords = function () {
    return [];
  };
  var perfTimeline = [];
  // `require('node:perf_hooks').performance` IS `globalThis.performance` in
  // Node, and it has to be here too: a second object is a second clock. This
  // one carried its own `now()` that multiplied the job's milliseconds by 1000,
  // so every timing Vite printed from this module was a thousand times too
  // large and a 45 s job logged a 200 s resolve.
  var performance = G.performance;
  performance.mark = function (name) {
    perfTimeline.push({name: name, entryType: 'mark', startTime: performance.now(), duration: 0});
  };
  performance.measure = function (name, start, end) {
    perfTimeline.push({name: name, entryType: 'measure', startTime: 0, duration: 0});
  };
  performance.getEntries = function () {
    return perfTimeline.slice();
  };
  performance.getEntriesByName = function (name) {
    return perfTimeline.filter(function (e) {
      return e.name === name;
    });
  };
  performance.getEntriesByType = function (type) {
    return perfTimeline.filter(function (e) {
      return e.entryType === type;
    });
  };
  performance.clearMarks = function () {
    perfTimeline = perfTimeline.filter(function (e) {
      return e.entryType !== 'mark';
    });
  };
  performance.clearMeasures = function () {};
  performance.toJSON = function () {
    return {timeOrigin: performance.timeOrigin};
  };
  var perf_hooks = {
    performance: performance,
    PerformanceObserver: PerformanceObserver,
    PerformanceEntry: PerformanceEntry,
    PerformanceMark: PerformanceEntry,
    PerformanceMeasure: PerformanceEntry,
    PerformanceObserverEntryList: function PerformanceObserverEntryList() {},
    monitorEventLoopDelay: function () {
      return {enable: function () {}, disable: function () {}, reset: function () {}, percentile: function () { return 0; }};
    },
    constants: {NODE_PERFORMANCE_GC_MAJOR: 4, NODE_PERFORMANCE_GC_MINOR: 1},
  };

