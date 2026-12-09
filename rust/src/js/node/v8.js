  // ---------------------------------------------------------------- v8/console
  var v8Built = null;
  function v8Module() {
    if (v8Built === null) v8Built = makeV8();
    return v8Built;
  }
  function makeV8() {
    function no() {
      throw new Error('AetoxUnsupported: the v8 heap snapshot and serialisation APIs are not implemented');
    }
    return {
      // The heap figures are the isolate's own, read through the bridge.
      getHeapStatistics: function () {
        var h = N.heap();
        return {
          total_heap_size: h.total,
          total_heap_size_executable: 0,
          total_physical_size: h.total,
          total_available_size: Math.max(0, h.limit - h.used),
          used_heap_size: h.used,
          heap_size_limit: h.limit,
          malloced_memory: 0,
          peak_malloced_memory: 0,
          does_zap_garbage: 0,
          number_of_native_contexts: 1,
          number_of_detached_contexts: 0,
          total_global_handles_size: 0,
          used_global_handles_size: 0,
          external_memory: 0,
        };
      },
      getHeapSpaceStatistics: function () {
        return [];
      },
      cachedDataVersionTag: function () {
        return 0;
      },
      setFlagsFromString: function () {},
      serialize: no,
      deserialize: no,
      DefaultSerializer: no,
      DefaultDeserializer: no,
      writeHeapSnapshot: no,
      getHeapSnapshot: no,
      takeCoverage: no,
      stopCoverage: no,
      queryObjects: no,
      GCProfiler: function GCProfiler() {
        this.start = function () {};
        this.stop = function () {
          return {version: 1, metrics: []};
        };
      },
      startupSnapshot: {
        isBuildingSnapshot: function () {
          return false;
        },
        addSerializeCallback: function () {},
        addDeserializeCallback: function () {},
        setDeserializeMainFunction: function () {},
      },
    };
  }

