  // ---------------------------------------------------------------- v8/console
  var v8Built = null;
  function v8Module() {
    if (v8Built === null) built('v8', (v8Built = makeV8()));
    return v8Built;
  }
  function makeV8() {
    function no() {
      throw new Error('AetoxUnsupported: the v8 heap snapshot and heap profiler APIs are not implemented');
    }

    // ---- heap snapshots --------------------------------------------------
    // `writeHeapSnapshot` is V8's own `HeapProfiler::TakeHeapSnapshot` behind
    // `N.v8WriteHeapSnapshot` (Rust, `inspector.rs`): the document on disk is
    // V8's untouched JSON, which is what lets Chrome DevTools open it. Node's
    // default name is `Heap-${yyyymmdd}-${hhmmss}-${pid}-${thread_id}.heapsnapshot`
    // with thread_id 0 on the main thread, and the call returns the path.
    function twoDigit(n) {
      return n < 10 ? '0' + n : String(n);
    }
    function defaultSnapshotName() {
      var d = new Date();
      return 'Heap-' + d.getFullYear() + twoDigit(d.getMonth() + 1) + twoDigit(d.getDate()) +
        '-' + twoDigit(d.getHours()) + twoDigit(d.getMinutes()) + twoDigit(d.getSeconds()) +
        '-' + process.pid + '-0.heapsnapshot';
    }
    function writeHeapSnapshot(filename, options) {
      // Node accepts `options` alone in the first position; so does this.
      if (filename !== null && typeof filename === 'object') {
        options = filename;
        filename = undefined;
      }
      var p = (filename === undefined || filename === null) ? defaultSnapshotName() : String(filename);
      return N.v8WriteHeapSnapshot(p, !!(options && options.exposeInternals));
    }
    function getHeapSnapshot(options) {
      var bytes = new Uint8Array(N.v8HeapSnapshotBytes());
      var Readable = globalThis.__aetoxBuiltins.stream.Readable;
      return Readable.from([bytes]);
    }

    // ---- structured clone ------------------------------------------------
    // `v8.serialize` is V8's own `ValueSerializer` reached through the bridge
    // (`N.v8Serialize`), so the bytes are the bytes node produces for the same
    // value: same class, same V8, same wire format. Nothing here defines a
    // format of its own.
    //
    // The serializer itself cannot be kept between calls — it belongs to the
    // scope it was made in — so each call is recorded as an operation and the
    // whole list is replayed into one serializer at `releaseBuffer()`. A
    // `Deserializer` reads the i-th value of its buffer on demand rather than
    // holding a live reader, which is why `readValue()` is a function of the
    // buffer and the number of values already read.
    function dataOf(v) {
      return b2s(toBytesOf(v));
    }
    function bufOf(ab) {
      return netBuf(new Uint8Array(ab));
    }

    function serialize(value) {
      return bufOf(N.v8Serialize([['header'], ['value', value]]));
    }
    function deserialize(buf) {
      // Node reads one value after the header, which is what index 0 is.
      return N.v8DeserializeAt(dataOf(buf), 0, []);
    }

    function Serializer() {
      if (!(this instanceof Serializer)) return new Serializer();
      this._ops = [];
    }
    Serializer.prototype.writeHeader = function () {
      this._ops.push(['header']);
    };
    Serializer.prototype.writeValue = function (value) {
      this._ops.push(['value', value]);
    };
    Serializer.prototype.writeUint32 = function (n) {
      this._ops.push(['u32', n >>> 0]);
    };
    Serializer.prototype.writeUint64 = function (n) {
      this._ops.push(['u64', typeof n === 'bigint' ? n : BigInt(n)]);
    };
    Serializer.prototype.writeDouble = function (n) {
      this._ops.push(['f64', +n]);
    };
    Serializer.prototype.writeRawBytes = function (bytes) {
      this._ops.push(['raw', dataOf(bytes)]);
    };
    Serializer.prototype.transferArrayBuffer = function (id, ab) {
      this._ops.push(['xfer', id >>> 0, ab]);
    };
    // V8 serialises a typed array as a typed array; treating its buffer as a
    // host object is the mode for an embedder with its own clone, which this
    // is not.
    Serializer.prototype._setTreatArrayBufferViewsAsHostObjects = function () {};
    Serializer.prototype.releaseBuffer = function () {
      var ops = this._ops;
      this._ops = [];
      return bufOf(N.v8Serialize(ops));
    };

    function Deserializer(buf) {
      if (!(this instanceof Deserializer)) return new Deserializer(buf);
      this._data = dataOf(buf);
      this._at = 0;
      this._transfers = [];
    }
    Deserializer.prototype.readHeader = function () {
      return N.v8DeserializeHeader(this._data) === true;
    };
    Deserializer.prototype.readValue = function () {
      // A read past the last value throws V8's own
      // `Unable to deserialize cloned data.`, which is Node's answer too.
      var v = N.v8DeserializeAt(this._data, this._at, this._transfers);
      this._at++;
      return v;
    };
    // The ArrayBuffers that travel by reference: the id is the one the
    // serializer wrote beside each of them, so the table is applied to every
    // reading of the buffer.
    Deserializer.prototype.transferArrayBuffer = function (id, ab) {
      this._transfers.push([id >>> 0, ab]);
    };
    // `readUint32`, `readUint64`, `readDouble` and `readRawBytes` read where the
    // previous call stopped, which V8 does not report and this reader does not
    // keep — so they are absent rather than wrong.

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
      serialize: serialize,
      deserialize: deserialize,
      Serializer: Serializer,
      Deserializer: Deserializer,
      // Node's own two names for the same pair: core's `DefaultSerializer` is a
      // `Serializer` with the delegate `serialize` uses, and there is nothing
      // left to differ — this runtime has the one delegate.
      DefaultSerializer: Serializer,
      DefaultDeserializer: Deserializer,
      writeHeapSnapshot: writeHeapSnapshot,
      getHeapSnapshot: getHeapSnapshot,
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

