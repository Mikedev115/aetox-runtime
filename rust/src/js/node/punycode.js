  // ---------------------------------------------------------------- punycode
  // `node:punycode` is RFC 3492 in pure arithmetic: no host call, no state, the
  // same answer on every machine. It is deprecated in Node and still shipped,
  // because the packages that reach for it (legacy `whatwg-url` builds, mail
  // tooling) import it at module scope and fail to load without it.
  //
  // The export list and `version` are Node's own — Node bundles punycode.js
  // 2.1.0 and hands `version` through, so a package that reads the version to
  // choose a code path sees what it sees under Node.
  var PUNY_MAX_INT = 2147483647;
  var PUNY_BASE = 36;
  var PUNY_T_MIN = 1;
  var PUNY_T_MAX = 26;
  var PUNY_SKEW = 38;
  var PUNY_DAMP = 700;
  var PUNY_INITIAL_BIAS = 72;
  var PUNY_INITIAL_N = 128;
  var PUNY_DELIMITER = '-';
  var PUNY_BASE_MINUS_T_MIN = PUNY_BASE - PUNY_T_MIN;

  function punyError(type) {
    // The three messages punycode.js throws, word for word: a caller that
    // branches on the text keeps working.
    throw new RangeError(
      type === 'overflow'
        ? 'Overflow: input needs wider integers to process'
        : type === 'not-basic'
          ? 'Illegal input >= 0x80 (not a basic code point)'
          : 'Invalid input'
    );
  }

  // UTF-16 string <-> code points. A surrogate pair is one code point, which is
  // what RFC 3492 numbers; reading the string char by char would encode an
  // astral character as two.
  function punyUcs2Decode(string) {
    var output = [];
    var counter = 0;
    var length = string.length;
    var value;
    var extra;
    while (counter < length) {
      value = string.charCodeAt(counter++);
      if (value >= 0xd800 && value <= 0xdbff && counter < length) {
        extra = string.charCodeAt(counter++);
        if ((extra & 0xfc00) === 0xdc00) {
          output.push(((value & 0x3ff) << 10) + (extra & 0x3ff) + 0x10000);
        } else {
          output.push(value);
          counter--;
        }
      } else {
        output.push(value);
      }
    }
    return output;
  }

  function punyUcs2Encode(array) {
    var output = '';
    for (var i = 0; i < array.length; i++) {
      var value = array[i];
      if (value > 0xffff) {
        value -= 0x10000;
        output += String.fromCharCode(((value >>> 10) & 0x3ff) | 0xd800);
        value = 0xdc00 | (value & 0x3ff);
      }
      output += String.fromCharCode(value);
    }
    return output;
  }

  function punyBasicToDigit(codePoint) {
    if (codePoint - 48 < 10) return codePoint - 22;
    if (codePoint - 65 < 26) return codePoint - 65;
    if (codePoint - 97 < 26) return codePoint - 97;
    return PUNY_BASE;
  }

  function punyDigitToBasic(digit, flag) {
    return digit + 22 + 75 * (digit < 26 ? 1 : 0) - ((flag !== 0 ? 1 : 0) << 5);
  }

  function punyAdapt(delta, numPoints, firstTime) {
    var k = 0;
    delta = firstTime ? Math.floor(delta / PUNY_DAMP) : delta >> 1;
    delta += Math.floor(delta / numPoints);
    while (delta > (PUNY_BASE_MINUS_T_MIN * PUNY_T_MAX) >> 1) {
      delta = Math.floor(delta / PUNY_BASE_MINUS_T_MIN);
      k += PUNY_BASE;
    }
    return Math.floor(k + ((PUNY_BASE_MINUS_T_MIN + 1) * delta) / (delta + PUNY_SKEW));
  }

  function punyDecode(input) {
    input = String(input);
    var output = [];
    var inputLength = input.length;
    var i = 0;
    var n = PUNY_INITIAL_N;
    var bias = PUNY_INITIAL_BIAS;
    var basic;
    var j;
    var index;
    var oldi;
    var w;
    var k;
    var digit;
    var t;
    var outputLength;
    var delimiterAt = input.lastIndexOf(PUNY_DELIMITER);
    if (delimiterAt < 0) delimiterAt = 0;
    for (j = 0; j < delimiterAt; ++j) {
      if (input.charCodeAt(j) >= 0x80) punyError('not-basic');
      output.push(input.charCodeAt(j));
    }
    for (index = delimiterAt > 0 ? delimiterAt + 1 : 0; index < inputLength; ) {
      oldi = i;
      w = 1;
      for (k = PUNY_BASE; ; k += PUNY_BASE) {
        if (index >= inputLength) punyError('invalid-input');
        digit = punyBasicToDigit(input.charCodeAt(index++));
        // The two failures are distinct and Node reports the first one first:
        // a character outside the basic set is invalid input, a value too big
        // for the integers is overflow.
        if (digit >= PUNY_BASE) punyError('invalid-input');
        if (digit > Math.floor((PUNY_MAX_INT - i) / w)) punyError('overflow');
        i += digit * w;
        t = k <= bias ? PUNY_T_MIN : k >= bias + PUNY_T_MAX ? PUNY_T_MAX : k - bias;
        if (digit < t) break;
        if (w > Math.floor(PUNY_MAX_INT / (PUNY_BASE - t))) punyError('overflow');
        w *= PUNY_BASE - t;
      }
      outputLength = output.length + 1;
      bias = punyAdapt(i - oldi, outputLength, oldi === 0);
      if (Math.floor(i / outputLength) > PUNY_MAX_INT - n) punyError('overflow');
      n += Math.floor(i / outputLength);
      i %= outputLength;
      output.splice(i++, 0, n);
    }
    return punyUcs2Encode(output);
  }

  function punyEncode(input) {
    var codePoints = punyUcs2Decode(String(input));
    var n = PUNY_INITIAL_N;
    var delta = 0;
    var bias = PUNY_INITIAL_BIAS;
    var output = [];
    var length = codePoints.length;
    var j;
    var m;
    var q;
    var k;
    var t;
    var currentValue;
    for (j = 0; j < length; ++j) {
      currentValue = codePoints[j];
      if (currentValue < 0x80) output.push(String.fromCharCode(currentValue));
    }
    var basicLength = output.length;
    var handledCPCount = basicLength;
    if (basicLength) output.push(PUNY_DELIMITER);
    while (handledCPCount < length) {
      m = PUNY_MAX_INT;
      for (j = 0; j < length; ++j) {
        currentValue = codePoints[j];
        if (currentValue >= n && currentValue < m) m = currentValue;
      }
      delta += (m - n) * (handledCPCount + 1);
      n = m;
      for (j = 0; j < length; ++j) {
        currentValue = codePoints[j];
        if (currentValue < n && ++delta > PUNY_MAX_INT) punyError('overflow');
        if (currentValue === n) {
          q = delta;
          for (k = PUNY_BASE; ; k += PUNY_BASE) {
            t = k <= bias ? PUNY_T_MIN : k >= bias + PUNY_T_MAX ? PUNY_T_MAX : k - bias;
            if (q < t) break;
            output.push(String.fromCharCode(punyDigitToBasic(t + ((q - t) % (PUNY_BASE - t)), 0)));
            q = Math.floor((q - t) / (PUNY_BASE - t));
          }
          output.push(String.fromCharCode(punyDigitToBasic(q, 0)));
          bias = punyAdapt(delta, handledCPCount + 1, handledCPCount === basicLength);
          delta = 0;
          ++handledCPCount;
        }
      }
      ++delta;
      ++n;
    }
    return output.join('');
  }

  // A domain is labels separated by a dot, and the dot has three Unicode
  // spellings plus an ideographic full stop; a single `@` splits the
  // credentials off first, exactly as punycode.js does it.
  var PUNY_REGEX_PUNYCODE = /^xn--/;
  var PUNY_REGEX_NON_ASCII = /[^\0-\x7E]/;
  var PUNY_REGEX_SEPARATORS = /[\x2E\u3002\uFF0E\uFF61]/g;

  function punyMapDomain(input, callback) {
    var parts = String(input).split('@');
    var result = '';
    var domain = parts[0];
    if (parts.length > 1) {
      result = parts[0] + '@';
      domain = parts[1];
    }
    domain = domain.replace(PUNY_REGEX_SEPARATORS, '\x2E');
    return result + domain.split('.').map(callback).join('.');
  }

  var punycodeBuilt = null;
  function punycodeModule() {
    if (punycodeBuilt !== null) return punycodeBuilt;
    punycodeBuilt = {
      version: '2.1.0',
      ucs2: { decode: punyUcs2Decode, encode: punyUcs2Encode },
      decode: punyDecode,
      encode: punyEncode,
      toASCII: function (input) {
        return punyMapDomain(input, function (string) {
          return PUNY_REGEX_NON_ASCII.test(string) ? 'xn--' + punyEncode(string) : string;
        });
      },
      toUnicode: function (input) {
        return punyMapDomain(input, function (string) {
          return PUNY_REGEX_PUNYCODE.test(string)
            ? punyDecode(string.slice(4).toLowerCase())
            : string;
        });
      },
    };
    return punycodeBuilt;
  }

  Object.defineProperty(G.__aetoxBuiltins, 'punycode', {
    configurable: true,
    enumerable: true,
    get: punycodeModule,
  });
