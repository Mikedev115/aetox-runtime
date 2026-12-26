  // ------------------------------------------------- what every program meets
  // `Buffer`, `path` and the text of a value are Node's own (`js/node-lib/`). The
  // prelude has plain ones to start with; these take their places.
  (function nodeBase() {
    var B = G.__aetoxBuiltins;
    var bufferMod = nodeRequire('buffer');
    // No shared pool: a small Buffer has its bytes to itself here, and what hands
    // `buf.buffer` to the host hands over nothing else.
    bufferMod.Buffer.poolSize = 0;
    G.Buffer = bufferMod.Buffer;
    B.buffer = G.__nodeBuffer = bufferMod;

    var glob = B.path && B.path.matchesGlob;
    var pathMod = nodeRequire('path');
    if (glob) pathMod.posix.matchesGlob = pathMod.win32.matchesGlob = glob;
    B.path = G.__nodePath = pathMod;

    // A line of plain words needs no formatter, and most lines are that.
    G.__aetoxFormat = function (args) {
      var out = '';
      for (var i = 0; i < args.length; i++) {
        var v = args[i];
        var t = typeof v;
        if (t === 'string' ? i === 0 && args.length > 1 && v.indexOf('%') >= 0 : (t !== 'number' || v === 0) && t !== 'boolean') {
          return nodeRequire('internal/util/inspect').format.apply(null, args);
        }
        out += i ? ' ' + v : v;
      }
      return out;
    };
    G.__aetoxInspect = nodeInspect;

    var Encoder = G.TextEncoder;
    Encoder.prototype.encode = function (s) {
      return new Uint8Array(s === undefined ? 0 : N.utf8Encode(String(s)));
    };
    Encoder.prototype.encodeInto = function (s, into) {
      s = String(s);
      if (!(into instanceof Uint8Array)) {
        throw new (nodeErrorsModule().codes.ERR_INVALID_ARG_TYPE)('dest', 'Uint8Array', into);
      }
      var read = 0;
      var written = 0;
      var bytes = new Uint8Array(N.utf8Encode(s));
      if (bytes.length <= into.length) {
        into.set(bytes);
        return { read: s.length, written: bytes.length };
      }
      while (read < s.length) {
        var c = s.codePointAt(read);
        var size = c < 128 ? 1 : c < 2048 ? 2 : c < 65536 ? 3 : 4;
        if (written + size > into.length) break;
        written += size;
        read += size === 4 ? 2 : 1;
      }
      into.set(bytes.subarray(0, written));
      return { read: read, written: written };
    };
  })();

