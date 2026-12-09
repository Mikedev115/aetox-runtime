  // ---------------------------------------------------------- string_decoder
  function StringDecoder(enc) {
    this.encoding = String(enc || 'utf8').toLowerCase().replace('-', '');
  }
  StringDecoder.prototype.write = function (buf) {
    if (typeof buf === 'string') return buf;
    var u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
    return G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(u8) : '';
  };
  StringDecoder.prototype.end = function (buf) {
    return buf ? this.write(buf) : '';
  };

