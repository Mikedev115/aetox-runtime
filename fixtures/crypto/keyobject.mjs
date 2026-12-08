// `KeyObject`: what a key says about itself, every export form it has, and
// the error each form it does not have raises. Key material is random, so
// only the shapes and the booleans are printed.
import {
  generateKeyPairSync,
  createPrivateKey,
  createPublicKey,
  createSecretKey,
  KeyObject,
} from 'node:crypto';

const rsa = generateKeyPairSync('rsa', { modulusLength: 2048 });
const ec = generateKeyPairSync('ec', { namedCurve: 'P-256' });

function header(pem) {
  return String(pem).split('\n')[0];
}
function code(fn) {
  try {
    fn();
    return 'no error';
  } catch (e) {
    return (e.constructor && e.constructor.name) + ' ' + e.code;
  }
}

console.log('rsa public type: ' + rsa.publicKey.type);
console.log('rsa private type: ' + rsa.privateKey.type);
console.log('rsa asymmetricKeyType: ' + rsa.publicKey.asymmetricKeyType);
console.log('rsa details keys: ' + Object.keys(rsa.publicKey.asymmetricKeyDetails).join(','));
console.log('rsa modulusLength: ' + rsa.publicKey.asymmetricKeyDetails.modulusLength);
console.log('rsa exponent: ' + typeof rsa.publicKey.asymmetricKeyDetails.publicExponent + ' ' + String(rsa.publicKey.asymmetricKeyDetails.publicExponent));
console.log('rsa symmetricKeySize: ' + String(rsa.publicKey.symmetricKeySize));
console.log('ec details: ' + JSON.stringify(ec.publicKey.asymmetricKeyDetails));
console.log('instanceof KeyObject: ' + (rsa.publicKey instanceof KeyObject));
console.log('equals self: ' + rsa.publicKey.equals(rsa.publicKey));
console.log('equals private/public: ' + rsa.privateKey.equals(rsa.publicKey));
console.log('toString: ' + String(rsa.publicKey));
console.log('export default: ' + header(rsa.publicKey.export({ type: 'spki', format: 'pem' })));
console.log('export pkcs1 public: ' + header(rsa.publicKey.export({ type: 'pkcs1', format: 'pem' })));
console.log('export pkcs1 private: ' + header(rsa.privateKey.export({ type: 'pkcs1', format: 'pem' })));
console.log('export pkcs8 private: ' + header(rsa.privateKey.export({ type: 'pkcs8', format: 'pem' })));
console.log('export der is Buffer: ' + Buffer.isBuffer(rsa.publicKey.export({ type: 'spki', format: 'der' })));
console.log('export der length: ' + rsa.publicKey.export({ type: 'spki', format: 'der' }).length);
console.log('public export pkcs8: ' + code(() => rsa.publicKey.export({ type: 'pkcs8', format: 'pem' })));
console.log('private export spki: ' + code(() => rsa.privateKey.export({ type: 'spki', format: 'pem' })));
console.log('ec export pkcs1: ' + code(() => ec.privateKey.export({ type: 'pkcs1', format: 'pem' })));
console.log('export no options: ' + code(() => rsa.publicKey.export()));

const secret = createSecretKey(Buffer.from('abc'));
console.log('secret type: ' + secret.type);
console.log('secret symmetricKeySize: ' + secret.symmetricKeySize);
console.log('secret asymmetricKeyType: ' + String(secret.asymmetricKeyType));
console.log('secret export length: ' + secret.export().length);
console.log('secret export jwk: ' + JSON.stringify(secret.export({ format: 'jwk' })));
console.log('secret export pem: ' + code(() => secret.export({ format: 'pem' })));
console.log('secret equals copy: ' + secret.equals(createSecretKey(Buffer.from('abc'))));

console.log('createPublicKey(private): ' + createPublicKey(rsa.privateKey).equals(rsa.publicKey));
console.log('createPrivateKey(public): ' + code(() => createPrivateKey(rsa.publicKey)));
console.log('createPublicKey(secret): ' + code(() => createPublicKey(secret)));
console.log('createPrivateKey(secret): ' + code(() => createPrivateKey(secret)));
console.log('createPublicKey(garbage): ' + code(() => createPublicKey('garbage')));
console.log('createPublicKey(): ' + code(() => createPublicKey()));
console.log('createPublicKey(number): ' + code(() => createPublicKey(5)));

const pem = rsa.publicKey.export({ type: 'spki', format: 'pem' });
console.log('pem round trip: ' + createPublicKey(pem).equals(rsa.publicKey));
const der = rsa.publicKey.export({ type: 'spki', format: 'der' });
console.log('der round trip: ' + createPublicKey({ key: der, format: 'der', type: 'spki' }).equals(rsa.publicKey));
console.log('public pem as private: ' + code(() => createPrivateKey({ key: pem, format: 'pem' })));
