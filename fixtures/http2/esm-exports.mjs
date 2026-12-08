// The ESM surface of `node:http2`: every name the module stub exports has to be
// the real thing, because a program that imports one gets it at load time and
// never sees a module that only answers when called.
//
//   .\bin\aetox-rt.exe run fixtures\http2\esm-exports.mjs
import http2, {
  connect,
  createServer,
  createSecureServer,
  Http2Session,
  ServerHttp2Session,
  ClientHttp2Session,
  Http2Stream,
  ServerHttp2Stream,
  ClientHttp2Stream,
  Http2Server,
  Http2SecureServer,
  Http2ServerRequest,
  Http2ServerResponse,
  constants,
  sensitiveHeaders,
  getDefaultSettings,
  getPackedSettings,
  getUnpackedSettings,
} from 'node:http2';

const results = [];
function check(name, ok) {
  results.push((ok ? 'ok ' : 'FAIL ') + name);
  if (!ok) process.exitCode = 1;
}

check('default export is the module', http2.connect === connect);
check('connect', typeof connect === 'function');
check('createServer', typeof createServer === 'function');
check('createSecureServer', typeof createSecureServer === 'function');
check('Http2Session', typeof Http2Session === 'function');
check('ServerHttp2Session extends Http2Session', ServerHttp2Session.prototype instanceof Http2Session);
check('ClientHttp2Session extends Http2Session', ClientHttp2Session.prototype instanceof Http2Session);
check('Http2Stream', typeof Http2Stream === 'function');
check('ServerHttp2Stream extends Http2Stream', ServerHttp2Stream.prototype instanceof Http2Stream);
check('ClientHttp2Stream extends Http2Stream', ClientHttp2Stream.prototype instanceof Http2Stream);
check('Http2Server', typeof Http2Server === 'function');
check('Http2SecureServer', typeof Http2SecureServer === 'function');
check('Http2ServerRequest', typeof Http2ServerRequest === 'function');
check('Http2ServerResponse', typeof Http2ServerResponse === 'function');
check('constants.HTTP2_HEADER_STATUS', constants.HTTP2_HEADER_STATUS === ':status');
check('constants.HTTP2_HEADER_PATH', constants.HTTP2_HEADER_PATH === ':path');
check('constants.NGHTTP2_REFUSED_STREAM', constants.NGHTTP2_REFUSED_STREAM === 7);
check('sensitiveHeaders is a symbol', typeof sensitiveHeaders === 'symbol');
check('getDefaultSettings().initialWindowSize', getDefaultSettings().initialWindowSize === 65535);
check('getPackedSettings round trip', getUnpackedSettings(getPackedSettings({maxFrameSize: 16384})).maxFrameSize === 16384);

for (const line of results) console.log(line);
