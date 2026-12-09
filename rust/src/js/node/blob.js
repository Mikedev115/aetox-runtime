  // ---- Blob/File ---------------------------------------------------------
  // `Response.clone()` and `undici`'s request bodies are Blobs. The bytes of
  // one are the concatenation of its parts, so this needs no codec.
  function blobBytes(parts) {
    var total = 0;
    var list = [];
    for (var i = 0; i < (parts || []).length; i++) {
      var p = parts[i];
      var u8 = p instanceof Blob ? p._bytes : toBytesOf(p);
      list.push(u8);
      total += u8.length;
    }
    var out = new Uint8Array(total);
    var at = 0;
    for (var k = 0; k < list.length; k++) {
      out.set(list[k], at);
      at += list[k].length;
    }
    return out;
  }

  function Blob(parts, opts) {
    if (!(this instanceof Blob)) return new Blob(parts, opts);
    this._bytes = blobBytes(parts);
    this.size = this._bytes.length;
    var t = String((opts && opts.type) || '');
    this.type = t && t.indexOf('/') > 0 ? t.toLowerCase() : '';
  }
  Blob.prototype.text = function () {
    return Promise.resolve(G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(this._bytes) : '');
  };
  Blob.prototype.arrayBuffer = function () {
    var copy = this._bytes.slice();
    return Promise.resolve(copy.buffer);
  };
  Blob.prototype.bytes = function () {
    return Promise.resolve(this._bytes.slice());
  };
  Blob.prototype.stream = function () {
    var u8 = this._bytes;
    return new ReadableStream({
      start: function (c) {
        if (u8.length) c.enqueue(u8);
        c.close();
      },
    });
  };
  Blob.prototype.slice = function (start, end, type) {
    var b = new Blob([]);
    b._bytes = this._bytes.slice(start || 0, end === undefined ? this._bytes.length : end);
    b.size = b._bytes.length;
    b.type = String(type || '');
    return b;
  };

  function File(parts, name, opts) {
    if (!(this instanceof File)) return new File(parts, name, opts);
    Blob.call(this, parts, opts);
    this.name = String(name);
    this.lastModified = (opts && opts.lastModified) || 0;
  }
  Object.setPrototypeOf(File.prototype, Blob.prototype);
  File.prototype.constructor = File;

  G.Blob = G.Blob || Blob;
  G.File = G.File || File;

