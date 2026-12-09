  // ---- transform ---------------------------------------------------------
  function TransformStream(transformer, writableStrategy, readableStrategy) {
    if (!(this instanceof TransformStream)) {
      return new TransformStream(transformer, writableStrategy, readableStrategy);
    }
    transformer = transformer || {};
    var controller = null;
    this.readable = new ReadableStream({
      start: function (c) {
        controller = c;
      },
    });
    var self = this;
    this.writable = new WritableStream({
      write: function (chunk) {
        if (typeof transformer.transform !== 'function') {
          controller.enqueue(chunk);
          return undefined;
        }
        return transformer.transform(chunk, controller);
      },
      close: function () {
        if (typeof transformer.flush === 'function') {
          return Promise.resolve(transformer.flush(controller)).then(function () {
            controller.close();
          });
        }
        controller.close();
      },
      abort: function (reason) {
        controller.error(reason);
      },
    });
  }

  function CountQueuingStrategy(opts) {
    this.highWaterMark = (opts && opts.highWaterMark) || 1;
  }
  CountQueuingStrategy.prototype.size = function () {
    return 1;
  };
  function ByteLengthQueuingStrategy(opts) {
    this.highWaterMark = (opts && opts.highWaterMark) || 1;
  }
  ByteLengthQueuingStrategy.prototype.size = function (chunk) {
    return chunk && chunk.byteLength !== undefined ? chunk.byteLength : 1;
  };

