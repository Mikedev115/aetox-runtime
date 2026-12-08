// The keyed half of `node:crypto`, against fixed inputs so that `node` and
// `aetox-rt` print the same lines: an HMAC, the two key-derivation functions,
// an AES-256-GCM round trip, the constant-time compare and the filler.
import {
  createHmac,
  pbkdf2Sync,
  scryptSync,
  createCipheriv,
  createDecipheriv,
  timingSafeEqual,
  randomFillSync,
} from 'node:crypto';

const hmac = createHmac('sha256', 'key').update('abc').digest('hex');
console.log('hmac: ' + hmac);

const pbkdf2 = pbkdf2Sync('pw', 'salt', 1000, 32, 'sha256').toString('hex');
console.log('pbkdf2: ' + pbkdf2);

const scrypt = scryptSync('pw', 'salt', 32).toString('hex');
console.log('scrypt: ' + scrypt);

const key = Buffer.from('000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f', 'hex');
const iv = Buffer.from('0f0e0d0c0b0a090807060504', 'hex');

const enc = createCipheriv('aes-256-gcm', key, iv);
const ciphertext = enc.update('hello gcm').toString('hex') + enc.final().toString('hex');
const tag = enc.getAuthTag();
console.log('gcm ciphertext: ' + ciphertext);
console.log('gcm tag: ' + tag.toString('hex'));

const dec = createDecipheriv('aes-256-gcm', key, iv);
dec.setAuthTag(tag);
const plaintext = dec.update(ciphertext, 'hex', 'utf8') + dec.final('utf8');
console.log('gcm decrypted: ' + plaintext);

console.log('timingSafeEqual equal: ' + timingSafeEqual(Buffer.from('abc'), Buffer.from('abc')));
console.log('timingSafeEqual different: ' + timingSafeEqual(Buffer.from('abc'), Buffer.from('abd')));
console.log('randomFillSync length: ' + randomFillSync(new Uint8Array(4)).length);
