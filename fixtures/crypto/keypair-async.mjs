// `generateKeyPair` in its three call shapes — callback, promise, and the
// synchronous one — plus `generateKey` for a symmetric key. A key pair is
// random, so what is printed is the shape of the answer and whether the pair
// it produced signs and verifies against itself.
import { generateKeyPair, generateKeyPairSync, generateKey, sign, verify } from 'node:crypto';
import { promisify } from 'node:util';

// Node's async pair generator is callback-only; the promise form is the one
// every package writes, `promisify(generateKeyPair)`, and it has to work.
const generateKeyPairAsync = promisify(generateKeyPair);
const generateKeyAsync = promisify(generateKey);

const message = Buffer.from('the message');
const code = (fn) => {
  try {
    fn();
    return 'no error';
  } catch (e) {
    return (e.constructor && e.constructor.name) + ' ' + e.code;
  }
};

function check(label, pair) {
  const sig = sign('sha256', message, pair.privateKey);
  console.log(label + ': ' + pair.publicKey.type + '/' + pair.privateKey.type + ' ' + pair.publicKey.asymmetricKeyType + ' verifies ' + verify('sha256', message, pair.publicKey, sig));
}

const fromPromise = await generateKeyPairAsync('ec', { namedCurve: 'P-256' });
check('promise', fromPromise);
console.log('no callback: ' + code(() => generateKeyPair('ec', { namedCurve: 'P-256' })));

// The callback form, awaited so its line lands in the same place both ways.
await new Promise((resolve) => {
  generateKeyPair('rsa', { modulusLength: 2048 }, (err, publicKey, privateKey) => {
    if (err) {
      console.log('callback: ' + err.message);
    } else {
      check('callback', { publicKey, privateKey });
    }
    resolve();
  });
});

const withEncoding = await generateKeyPairAsync('rsa', {
  modulusLength: 2048,
  publicKeyEncoding: { type: 'spki', format: 'pem' },
  privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
});
console.log('encoded pair: ' + typeof withEncoding.publicKey + ' ' + String(withEncoding.publicKey).split('\n')[0]);

console.log('unknown type: ' + code(() => generateKeyPairSync('nope')));
console.log('unknown curve: ' + code(() => generateKeyPairSync('ec', { namedCurve: 'P-999' })));

const hmacKey = await generateKeyAsync('hmac', { length: 128 });
console.log('generateKey hmac: ' + hmacKey.type + ' ' + hmacKey.symmetricKeySize);
