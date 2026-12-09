  // ------------------------------------------------------------- querystring
  var querystring = {
    escape: function (s) {
      return encodeURIComponent(String(s));
    },
    unescape: function (s) {
      try {
        return decodeURIComponent(String(s));
      } catch (e) {
        return String(s);
      }
    },
    stringify: function (obj, sep, eq) {
      sep = sep || '&';
      eq = eq || '=';
      var out = [];
      Object.keys(obj || {}).forEach(function (k) {
        var v = obj[k];
        if (v === null || v === undefined) return;
        var list = Array.isArray(v) ? v : [v];
        list.forEach(function (one) {
          out.push(encodeURIComponent(k) + eq + encodeURIComponent(typeof one === 'boolean' || typeof one === 'number' ? String(one) : one));
        });
      });
      return out.join(sep);
    },
    parse: function (qs, sep, eq) {
      sep = sep || '&';
      eq = eq || '=';
      var out = Object.create(null);
      var text = String(qs || '');
      if (text.charAt(0) === '?') text = text.slice(1);
      if (!text) return out;
      text.split(sep).forEach(function (pair) {
        if (!pair) return;
        var i = pair.indexOf(eq);
        var k = i < 0 ? pair : pair.slice(0, i);
        var v = i < 0 ? '' : pair.slice(i + 1);
        try {
          k = decodeURIComponent(k.replace(/\+/g, ' '));
          v = decodeURIComponent(v.replace(/\+/g, ' '));
        } catch (e) {
          /* a malformed escape stays as written, as Node does */
        }
        if (out[k] === undefined) out[k] = v;
        else if (Array.isArray(out[k])) out[k].push(v);
        else out[k] = [out[k], v];
      });
      return out;
    },
  };

