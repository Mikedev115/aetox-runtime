// `crypto.webcrypto` and `crypto.subtle`: the algorithms a package reaches
// for — digest, HMAC, AES-GCM/CBC, RSASSA-PKCS1-v1_5, ECDSA, HKDF and
// PBKDF2. Keys are random, so what is printed is the shape of the answer and
// whether the round trip comes back.
import { webcrypto, subtle } from 'node:crypto';

const s = webcrypto.subtle;
const hex = (v) => Buffer.from(v).toString('hex');

console.log('subtle is webcrypto.subtle: ' + (subtle === s));
console.log('webcrypto tag: ' + Object.prototype.toString.call(webcrypto));

console.log('digest: ' + hex(await s.digest('SHA-256', Buffer.from('abc'))));
console.log('digest SHA-1: ' + hex(await s.digest({ name: 'SHA-1' }, Buffer.from('abc'))));

const hmac = await s.importKey('raw', Buffer.from('secret'), { name: 'HMAC', hash: 'SHA-256' }, true, ['sign', 'verify']);
console.log('hmac key: ' + hmac.type + ' ' + hmac.extractable + ' ' + hmac.usages.join(',') + ' ' + hmac.algorithm.name + ' ' + hmac.algorithm.hash.name + ' ' + hmac.algorithm.length);
const mac = await s.sign('HMAC', hmac, Buffer.from('abc'));
console.log('hmac sign: ' + hex(mac));
console.log('hmac verify: ' + (await s.verify('HMAC', hmac, mac, Buffer.from('abc'))));
console.log('hmac verify wrong: ' + (await s.verify('HMAC', hmac, mac, Buffer.from('abd'))));
console.log('hmac export: ' + (await s.exportKey('raw', hmac)).byteLength);

const aes = await s.generateKey({ name: 'AES-GCM', length: 256 }, true, ['encrypt', 'decrypt']);
const iv = new Uint8Array(12);
const sealed = await s.encrypt({ name: 'AES-GCM', iv }, aes, Buffer.from('hello gcm'));
console.log('aes-gcm ciphertext length: ' + sealed.byteLength);
console.log('aes-gcm round trip: ' + Buffer.from(await s.decrypt({ name: 'AES-GCM', iv }, aes, sealed)).toString());
console.log('aes key: ' + aes.algorithm.name + ' ' + aes.algorithm.length + ' ' + aes.usages.join(','));

const cbc = await s.generateKey({ name: 'AES-CBC', length: 128 }, true, ['encrypt', 'decrypt']);
const cbcIv = new Uint8Array(16);
const cbcCt = await s.encrypt({ name: 'AES-CBC', iv: cbcIv }, cbc, Buffer.from('hello cbc'));
console.log('aes-cbc ciphertext length: ' + cbcCt.byteLength);
console.log('aes-cbc round trip: ' + Buffer.from(await s.decrypt({ name: 'AES-CBC', iv: cbcIv }, cbc, cbcCt)).toString());

const hkdfKey = await s.importKey('raw', Buffer.from('input key material'), 'HKDF', false, ['deriveBits']);
const bits = await s.deriveBits({ name: 'HKDF', hash: 'SHA-256', salt: Buffer.from('a salt'), info: Buffer.from('context') }, hkdfKey, 256);
console.log('hkdf bits: ' + hex(bits));

const pbkdfKey = await s.importKey('raw', Buffer.from('password'), 'PBKDF2', false, ['deriveBits']);
const pbkdfBits = await s.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: Buffer.from('salt'), iterations: 1000 }, pbkdfKey, 256);
console.log('pbkdf2 bits: ' + hex(pbkdfBits));

const rsaPair = await s.generateKey({ name: 'RSASSA-PKCS1-v1_5', modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: 'SHA-256' }, true, ['sign', 'verify']);
const rsaSig = await s.sign({ name: 'RSASSA-PKCS1-v1_5' }, rsaPair.privateKey, Buffer.from('abc'));
console.log('rsa sign length: ' + rsaSig.byteLength);
console.log('rsa verify: ' + (await s.verify({ name: 'RSASSA-PKCS1-v1_5' }, rsaPair.publicKey, rsaSig, Buffer.from('abc'))));

const ecPair = await s.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify']);
const ecSig = await s.sign({ name: 'ECDSA', hash: 'SHA-256' }, ecPair.privateKey, Buffer.from('abc'));
console.log('ecdsa sign length: ' + ecSig.byteLength);
console.log('ecdsa verify: ' + (await s.verify({ name: 'ECDSA', hash: 'SHA-256' }, ecPair.publicKey, ecSig, Buffer.from('abc'))));
console.log('ecdsa verify wrong: ' + (await s.verify({ name: 'ECDSA', hash: 'SHA-256' }, ecPair.publicKey, ecSig, Buffer.from('abd'))));

const spki = await s.exportKey('spki', ecPair.publicKey);
console.log('spki length: ' + spki.byteLength);
const imported = await s.importKey('spki', spki, { name: 'ECDSA', namedCurve: 'P-256', hash: 'SHA-256' }, true, ['verify']);
console.log('spki verify: ' + (await s.verify({ name: 'ECDSA', hash: 'SHA-256' }, imported, ecSig, Buffer.from('abc'))));

console.log('getRandomValues length: ' + webcrypto.getRandomValues(new Uint8Array(16)).length);
const uuid = webcrypto.randomUUID();
console.log('randomUUID shape: ' + (uuid.length === 36 && uuid[14] === '4' && '89ab'.indexOf(uuid[19]) >= 0));
