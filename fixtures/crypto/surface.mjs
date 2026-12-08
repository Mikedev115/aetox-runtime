// The calls real packages reach for after the hashing and cipher basics:
// HKDF, the padding constants, the cipher inventory, symmetric key
// generation, RSA encryption in all four directions, and the class names.
// Nothing random is printed — only lengths, types and round-trip results.
import {
  hkdfSync,
  hkdf,
  constants,
  getFips,
  setFips,
  setEngine,
  secureHeapUsed,
  getCipherInfo,
  generateKeySync,
  generateKeyPairSync,
  publicEncrypt,
  privateDecrypt,
  privateEncrypt,
  publicDecrypt,
  randomFill,
  randomUUID,
  getRandomValues,
  createHash,
  Hash,
  Hmac,
  Sign,
  Verify,
  Cipher,
  Cipheriv,
  Decipher,
  Decipheriv,
  Certificate,
} from 'node:crypto';

const hex = (v) => Buffer.from(v).toString('hex');
const code = (fn) => {
  try {
    fn();
    return 'no error';
  } catch (e) {
    return (e.constructor && e.constructor.name) + ' ' + e.code;
  }
};

const ikm = Buffer.from('input key material');
const salt = Buffer.from('a salt');
const info = Buffer.from('context');
const hk = hkdfSync('sha256', ikm, salt, info, 32);
console.log('hkdfSync is ArrayBuffer: ' + (hk instanceof ArrayBuffer));
console.log('hkdfSync: ' + hex(hk));
console.log('hkdfSync sha512: ' + hex(hkdfSync('sha512', ikm, salt, info, 16)));

hkdf('sha256', ikm, salt, info, 32, (err, key) => {
  console.log('hkdf: ' + (err ? 'error' : hex(key)));
});

console.log('RSA_PKCS1_PADDING: ' + constants.RSA_PKCS1_PADDING);
console.log('RSA_PKCS1_OAEP_PADDING: ' + constants.RSA_PKCS1_OAEP_PADDING);
console.log('RSA_NO_PADDING: ' + constants.RSA_NO_PADDING);
console.log('TLS1_3_VERSION: ' + constants.TLS1_3_VERSION);
console.log('ENGINE_METHOD_ALL: ' + constants.ENGINE_METHOD_ALL);
console.log('constants count: ' + Object.keys(constants).length);
console.log('getFips: ' + getFips());
console.log('setFips: ' + code(() => setFips(0)));
console.log('setEngine: ' + code(() => setEngine('nope')));
console.log('secureHeapUsed: ' + JSON.stringify(secureHeapUsed()));

console.log('cipherInfo gcm: ' + JSON.stringify(getCipherInfo('aes-256-gcm')));
console.log('cipherInfo cbc: ' + JSON.stringify(getCipherInfo('aes-128-cbc')));
console.log('cipherInfo by nid: ' + JSON.stringify(getCipherInfo(901)).slice(0, 20));
console.log('cipherInfo unknown: ' + String(getCipherInfo('nope')));

const hmacKey = generateKeySync('hmac', { length: 256 });
console.log('generateKeySync hmac: ' + hmacKey.type + ' ' + hmacKey.symmetricKeySize);
const aesKey = generateKeySync('aes', { length: 128 });
console.log('generateKeySync aes: ' + aesKey.type + ' ' + aesKey.symmetricKeySize);
console.log('generateKeySync bad type: ' + code(() => generateKeySync('nope', { length: 8 })));

randomFill(new Uint8Array(8), (err, buf) => {
  console.log('randomFill: ' + (err ? 'error' : buf.length));
});

const uuid = randomUUID();
console.log('randomUUID shape: ' + (uuid.length === 36 && uuid[14] === '4' && '89ab'.indexOf(uuid[19]) >= 0));
console.log('getRandomValues length: ' + getRandomValues(new Uint8Array(16)).length);

console.log('Hash: ' + (typeof Hash === 'function') + ' ' + (createHash('sha256') instanceof Hash));
console.log('Hmac: ' + (typeof Hmac === 'function'));
console.log('Sign: ' + (typeof Sign === 'function'));
console.log('Verify: ' + (typeof Verify === 'function'));
console.log('Cipher family: ' + [typeof Cipher, typeof Cipheriv, typeof Decipher, typeof Decipheriv].join(','));
console.log('Certificate: ' + (new Certificate() instanceof Certificate));

const rsa = generateKeyPairSync('rsa', { modulusLength: 2048 });
const pkcs1 = publicEncrypt({ key: rsa.publicKey, padding: constants.RSA_PKCS1_PADDING }, Buffer.from('hello pkcs1'));
console.log('pkcs1 length: ' + pkcs1.length);
console.log('pkcs1 round trip: ' + privateDecrypt({ key: rsa.privateKey, padding: constants.RSA_PKCS1_PADDING }, pkcs1).toString());
const oaep = publicEncrypt({ key: rsa.publicKey, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: 'sha256' }, Buffer.from('hello oaep'));
console.log('oaep round trip: ' + privateDecrypt({ key: rsa.privateKey, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: 'sha256' }, oaep).toString());
const oaepDefault = publicEncrypt(rsa.publicKey, Buffer.from('default oaep'));
console.log('oaep default round trip: ' + privateDecrypt(rsa.privateKey, oaepDefault).toString());
const signed = privateEncrypt(rsa.privateKey, Buffer.from('raw message'));
console.log('privateEncrypt length: ' + signed.length);
console.log('publicDecrypt round trip: ' + publicDecrypt(rsa.publicKey, signed).toString());
