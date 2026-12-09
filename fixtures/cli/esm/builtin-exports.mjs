// Every one of these is a name the module object carries but the ESM wrapper of
// that module used to leave out: `require('node:events')` answered,
// `import { EventEmitterAsyncResource } from 'node:events'` did not. One named
// import per module, one line per name, and the same lines on Node.
//
// The values are printed by `typeof` on purpose: two runtimes print a function,
// a class or a string differently, and what this fixture is proving is that the
// name is exportable at all, not that both spellings of a value match.
import { EventEmitter, EventEmitterAsyncResource } from 'node:events';
import {
    _isArrayBufferView, _isUint8Array, _uint8ArrayToBuffer, destroy, duplexPair,
    isDestroyed, isDisturbed, isErrored,
} from 'node:stream';
import {
    SocketAddress, getDefaultAutoSelectFamily, getDefaultAutoSelectFamilyAttemptTimeout,
    setDefaultAutoSelectFamily, setDefaultAutoSelectFamilyAttemptTimeout,
} from 'node:net';
import { DEFAULT_CIPHERS, DEFAULT_ECDH_CURVE, convertALPNProtocols } from 'node:tls';
import {
    Assert, CallTracker, doesNotMatch, doesNotReject, notDeepEqual,
    partialDeepStrictEqual,
} from 'node:assert';
import { Performance, PerformanceResourceTiming } from 'node:perf_hooks';
import { isInternalThread, threadName } from 'node:worker_threads';
import { getPriority, setPriority } from 'node:os';
import {
    Dir, F_OK, FileReadStream, FileWriteStream, ReadStream, R_OK, W_OK, WriteStream, X_OK,
    _toUnixTimestamp, fchmod, fchmodSync, fchown, fchownSync, fdatasync, fdatasyncSync,
    fsync, fsyncSync, ftruncate, ftruncateSync, glob, globSync, openAsBlob, readlink,
} from 'node:fs';
import { glob as globPromise } from 'node:fs/promises';
import { decode, encode, unescapeBuffer } from 'node:querystring';
import { fileURLToPathBuffer, resolve, resolveObject } from 'node:url';
import { _makeLong, matchesGlob } from 'node:path';
import { SCHED_NONE, SCHED_RR, schedulingPolicy } from 'node:cluster';
import { Blob, INSPECT_MAX_BYTES, SlowBuffer } from 'node:buffer';
import { WebSocket } from 'node:http';
import { promises as readlinePromises } from 'node:readline';

const pairs = [
    ['events.EventEmitter', EventEmitter],
    ['events.EventEmitterAsyncResource', EventEmitterAsyncResource],
    ['stream._isArrayBufferView', _isArrayBufferView],
    ['stream._isUint8Array', _isUint8Array],
    ['stream._uint8ArrayToBuffer', _uint8ArrayToBuffer],
    ['stream.destroy', destroy],
    ['stream.duplexPair', duplexPair],
    ['stream.isDestroyed', isDestroyed],
    ['stream.isDisturbed', isDisturbed],
    ['stream.isErrored', isErrored],
    ['net.SocketAddress', SocketAddress],
    ['net.getDefaultAutoSelectFamily', getDefaultAutoSelectFamily],
    ['net.getDefaultAutoSelectFamilyAttemptTimeout', getDefaultAutoSelectFamilyAttemptTimeout],
    ['net.setDefaultAutoSelectFamily', setDefaultAutoSelectFamily],
    ['net.setDefaultAutoSelectFamilyAttemptTimeout', setDefaultAutoSelectFamilyAttemptTimeout],
    ['tls.DEFAULT_CIPHERS', DEFAULT_CIPHERS],
    ['tls.DEFAULT_ECDH_CURVE', DEFAULT_ECDH_CURVE],
    ['tls.convertALPNProtocols', convertALPNProtocols],
    ['assert.Assert', Assert],
    ['assert.CallTracker', CallTracker],
    ['assert.doesNotMatch', doesNotMatch],
    ['assert.doesNotReject', doesNotReject],
    ['assert.notDeepEqual', notDeepEqual],
    ['assert.partialDeepStrictEqual', partialDeepStrictEqual],
    ['perf_hooks.Performance', Performance],
    ['perf_hooks.PerformanceResourceTiming', PerformanceResourceTiming],
    ['worker_threads.isInternalThread', isInternalThread],
    ['worker_threads.threadName', threadName],
    ['os.getPriority', getPriority],
    ['os.setPriority', setPriority],
    ['fs.Dir', Dir],
    ['fs.ReadStream', ReadStream],
    ['fs.WriteStream', WriteStream],
    ['fs.FileReadStream', FileReadStream],
    ['fs.FileWriteStream', FileWriteStream],
    ['fs.F_OK', F_OK],
    ['fs.R_OK', R_OK],
    ['fs.W_OK', W_OK],
    ['fs.X_OK', X_OK],
    ['fs._toUnixTimestamp', _toUnixTimestamp],
    ['fs.glob', glob],
    ['fs.globSync', globSync],
    ['fs.openAsBlob', openAsBlob],
    ['fs.readlink', readlink],
    ['fs.fdatasync', fdatasync],
    ['fs.fdatasyncSync', fdatasyncSync],
    ['fs.fsync', fsync],
    ['fs.fsyncSync', fsyncSync],
    ['fs.ftruncate', ftruncate],
    ['fs.ftruncateSync', ftruncateSync],
    ['fs.fchmod', fchmod],
    ['fs.fchmodSync', fchmodSync],
    ['fs.fchown', fchown],
    ['fs.fchownSync', fchownSync],
    ['fs/promises.glob', globPromise],
    ['querystring.encode', encode],
    ['querystring.decode', decode],
    ['querystring.unescapeBuffer', unescapeBuffer],
    ['url.resolve', resolve],
    ['url.resolveObject', resolveObject],
    ['url.fileURLToPathBuffer', fileURLToPathBuffer],
    ['path._makeLong', _makeLong],
    ['path.matchesGlob', matchesGlob],
    ['cluster.SCHED_NONE', SCHED_NONE],
    ['cluster.SCHED_RR', SCHED_RR],
    ['cluster.schedulingPolicy', schedulingPolicy],
    ['buffer.INSPECT_MAX_BYTES', INSPECT_MAX_BYTES],
    ['buffer.Blob', Blob],
    ['buffer.SlowBuffer', SlowBuffer],
    ['http.WebSocket', WebSocket],
    ['readline.promises', readlinePromises],
];

for (const [name, value] of pairs) {
    console.log(`${name} ${typeof value}`);
}
