// One fact per line, so the same file run on node and on aetox-rt can be
// compared byte for byte. Everything printed here is deterministic: no paths,
// no pids, no clocks.
import punycode from "node:punycode";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("version", punycode.version);
say("toASCII ascii", punycode.toASCII("example.com"));
say("toASCII unicode", punycode.toASCII("mañana.com"));
say("toASCII astral", punycode.toASCII("☃-⌘.com"));
say("toASCII unchanged xn", punycode.toASCII("xn--maana-pta.com"));
say("toUnicode puny", punycode.toUnicode("xn--maana-pta.com"));
say("toUnicode ascii", punycode.toUnicode("example.com"));
say("encode", punycode.encode("mañana"));
say("encode astral", punycode.encode("\u{1D306}"));
say("decode", punycode.decode("maana-pta"));
say("decode astral", punycode.decode("n3h"));
say("ucs2 decode", punycode.ucs2.decode("a\u{1D306}b"));
say("ucs2 encode", punycode.ucs2.encode([97, 0x1d306, 98]));
say("roundtrip", punycode.toUnicode(punycode.toASCII("日本語.jp")));
// A code point above 127 has to leave the basic plane and come back: the RFC
// 3492 error the round trip is checked against.
let bad = null;
try {
  punycode.decode("ü");
} catch (e) {
  bad = e.constructor.name + ": " + e.message;
}
say("decode non-basic throws", bad);
say("keys", Object.keys(punycode).sort());
