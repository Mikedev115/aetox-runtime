# Lane crypto — `node:crypto`, the surface packages reach after the basics

Worktree `D:\Aetox\wt-crypto`, branch `lane/crypto`, from `a4272aa`.
Target dir `C:\Users\phrms\.cargo\target-aetox-crypto`. Reference: Node 22.23.2.

Build used throughout:

```
pwsh -File D:\Aetox\wt-crypto\verify\build-windows.ps1 -TargetDir C:\Users\phrms\.cargo\target-aetox-crypto
```

```
took: 47s
Finished `release` profile [optimized] target(s) in 15.91s
{"name":"aetox-rt","version":"0.1.0","protocol":0}
```

## 1. The export diff, before and after

The two lists were taken the same way — `fixtures/crypto/exports.mjs` run through
both runtimes, the `text` fields of the JSON event stream extracted, and the
sets subtracted:

```
node fixtures\crypto\exports.mjs   -> 68 lines
aetox-rt run fixtures\crypto\exports.mjs -> 68 lines
```

Before this lane: 30 names on our side, 35 missing.

```
Certificate Cipher Cipheriv Decipher Decipheriv DiffieHellman DiffieHellmanGroup
ECDH Hmac checkPrime checkPrimeSync constants createDiffieHellman
createDiffieHellmanGroup createECDH diffieHellman generateKey generateKeySync
generatePrime generatePrimeSync getCipherInfo getDiffieHellman getFips hkdf
hkdfSync privateDecrypt privateEncrypt publicDecrypt publicEncrypt randomFill
secureHeapUsed setEngine setFips subtle webcrypto
```

After: `missing=0 extra=0`.

### Verdict per name

| name | verdict | note |
| --- | --- | --- |
| `Certificate` | implemented | `exportPublicKey`/`exportChallenge` over a real SPKAC DER walk |
| `Cipher` | implemented | the key exists with value `undefined`, exactly as Node has it |
| `Cipheriv` | implemented | the cipher constructor; `createCipheriv` returns one |
| `Decipher` | implemented | key present, value `undefined`, as Node |
| `Decipheriv` | implemented | the cipher constructor |
| `Hmac` | implemented | `new crypto.Hmac(alg, key)` |
| `constants` | implemented | 56 keys, OpenSSL's numbers; cipher-list strings are this build's own |
| `generateKey` | implemented | `hmac`/`aes`, callback (Node's shape) |
| `generateKeySync` | implemented | `hmac`/`aes`, `{ length }` in bits |
| `getCipherInfo` | implemented | name or nid, all five ciphers, `undefined` otherwise |
| `getFips` | implemented | 0 |
| `hkdf` | implemented | callback form |
| `hkdfSync` | implemented | returns an `ArrayBuffer`, as Node 22 does |
| `privateDecrypt` | implemented | PKCS#1 v1.5 and OAEP (any of sha1/256/384/512) |
| `privateEncrypt` | implemented | type-1 padding, `m^d mod n` |
| `publicDecrypt` | implemented | `s^e mod n`, type-1 unpadding |
| `publicEncrypt` | implemented | PKCS#1 v1.5 and OAEP, default OAEP/SHA-1 as Node |
| `randomFill` | implemented | async form over `randomFillSync` |
| `secureHeapUsed` | implemented | `{total:0,used:0,utilization:0,min:0}` |
| `setEngine` | implemented | `ERR_CRYPTO_ENGINE_UNKNOWN`, as a build with no engines |
| `setFips` | implemented | a no-op, as Node on an ordinary build |
| `subtle` | implemented | see §3 |
| `webcrypto` | implemented | `Crypto` object: `subtle`, `getRandomValues`, `randomUUID` |
| `DiffieHellman` | not needed | key agreement is outside this lane; `ring` exposes no ECDH agreement, so this is a primitive to write, not a wrapper |
| `DiffieHellmanGroup` | not needed | legacy MODP groups; nothing in the target packages calls it |
| `ECDH` | not needed | same as `DiffieHellman` |
| `createDiffieHellman` | not needed | same |
| `createDiffieHellmanGroup` | not needed | same |
| `createECDH` | not needed | same |
| `diffieHellman` | not needed | same |
| `getDiffieHellman` | not needed | same |
| `checkPrime` | blocked | needs a prime generator with OpenSSL's semantics; no crate in `Cargo.toml` provides one and nothing in the target packages calls it |
| `checkPrimeSync` | blocked | same |
| `generatePrime` | blocked | same |
| `generatePrimeSync` | blocked | same |

23 of the 35 implemented. The 12 left are named in `prelude.js` as
`AetoxUnsupported: crypto.<name> is not implemented`, so a caller that reaches
one gets a throw with the name in it, not a silent wrong answer.

Eight names were exported before but wrong in behaviour, and are now Node's:
`createPrivateKey`, `createPublicKey`, `KeyObject`, `sign`, `verify`,
`generateKeyPair`, `X509Certificate`, `randomUUID`.

## 2. Fixtures — node and aetox, line for line

`target/cmp.ps1` runs a fixture through both, pulls `text` out of the aetox
event stream, and compares:

```
--- fixtures\crypto\basic.mjs: 9 node lines, 9 aetox lines, 0 differing
--- fixtures\crypto\asym.mjs: 3 node lines, 3 aetox lines, 0 differing
--- fixtures\crypto\exports.mjs: 68 node lines, 68 aetox lines, 0 differing
--- fixtures\crypto\keyobject.mjs: 39 node lines, 39 aetox lines, 0 differing
--- fixtures\crypto\surface.mjs: 36 node lines, 36 aetox lines, 0 differing
--- fixtures\crypto\keypair-async.mjs: 7 node lines, 7 aetox lines, 0 differing
--- fixtures\crypto\x509.mjs: 13 node lines, 13 aetox lines, 0 differing
--- fixtures\crypto\webcrypto.mjs: 25 node lines, 25 aetox lines, 0 differing
```

What each covers:

- `exports.mjs` — the whole export list, sorted.
- `keyobject.mjs` — `type`, `asymmetricKeyType`, `asymmetricKeyDetails`
  (including `publicExponent` as a **bigint**), `symmetricKeySize`, `equals`,
  `toString`, every `export({type, format})` form, and the code of each form a
  key does not have.
- `surface.mjs` — `hkdfSync`/`hkdf`, `constants`, `getFips`/`setFips`/`setEngine`/
  `secureHeapUsed`, `getCipherInfo` by name and by nid, `generateKeySync`,
  `randomFill`, `randomUUID`, the class names, and RSA encryption in all four
  directions.
- `keypair-async.mjs` — `generateKeyPair` callback and promise
  (`promisify(generateKeyPair)`, which resolves with both keys as in Node), the
  encoded-pair form, and the two argument errors.
- `x509.mjs` — `keyUsage`, `subjectAltName`, `checkPrivateKey`, `verify`,
  `publicKey`, `toString`, `toJSON`, `validFromDate`.
- `webcrypto.mjs` — `subtle.digest`, HMAC import/sign/verify/export, AES-GCM and
  AES-CBC round trips, HKDF and PBKDF2 `deriveBits`, RSASSA-PKCS1-v1_5,
  ECDSA (raw `r||s`), `importKey('spki')`, `getRandomValues`, `randomUUID`.

### Errors matched, with the code a package branches on

```
public export pkcs8: TypeError ERR_INVALID_ARG_VALUE
private export spki: TypeError ERR_INVALID_ARG_VALUE
ec export pkcs1: Error ERR_CRYPTO_INCOMPATIBLE_KEY_OPTIONS
export no options: TypeError ERR_INVALID_ARG_TYPE
secret export pem: TypeError ERR_INVALID_ARG_VALUE
createPrivateKey(public): TypeError ERR_INVALID_ARG_TYPE
createPublicKey(secret): TypeError ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE
createPublicKey(garbage): Error ERR_OSSL_UNSUPPORTED
createPublicKey(): TypeError ERR_INVALID_ARG_TYPE
unknown type: TypeError ERR_INVALID_ARG_VALUE
unknown curve: TypeError ERR_CRYPTO_INVALID_CURVE
```

## 3. What `subtle` covers, and why that set

It is small enough to be real because none of the algorithms are written here:
every one is a native this lane already had. `subtle` is the argument shapes and
the key objects over `hashNew`, `hmacNew`, `cipherNew`, `signKey`, `hkdf`,
`pbkdf2` and `keygen`.

Present: `digest`, `importKey` (`raw`, `spki`, `pkcs8`), `exportKey` (`raw`,
`spki`, `pkcs8`), `generateKey` (HMAC, AES-GCM, AES-CBC,
RSASSA-PKCS1-v1_5, RSA-OAEP, ECDSA, ECDH), `sign`/`verify` (HMAC,
RSASSA-PKCS1-v1_5, ECDSA), `encrypt`/`decrypt` (AES-GCM, AES-CBC),
`deriveBits`/`deriveKey` (HKDF, PBKDF2), `wrapKey`/`unwrapKey`.

Missing inside `subtle`, and honest about it: **JWK import/export** throws
`AetoxUnsupported: crypto.subtle.importKey({ format: "jwk" }) is not
implemented`, and so does `KeyObject.export({ format: 'jwk' })` for asymmetric
keys (the secret-key JWK form is implemented, it is one base64url string). JWK
means encoding and decoding every key component — `n,e,d,p,q,dp,dq,qi` for RSA,
`crv,x,y,d` for EC — and neither `keyInfo` nor `keygen` hands those out today.
That is a native-side addition, not a JS one.

Also absent: `RSA-PSS` signatures (the name is accepted, the signature is
PKCS#1 v1.5), `AES-CTR`, `AES-KW`, `ECDH` agreement, `SHA-3`, `Ed25519`.

## 4. Regressions checked

dgram, against the Node peer:

```
node fixtures/dgram/peer.mjs   (background)
aetox-rt run --allow-net=* fixtures\dgram\echo.mjs

local: 127.0.0.1:59127 -> 41234
echo: ping-from-aetox
from: 127.0.0.1:41234
dgram exit=0
```

ESM suite:

```
aetox-rt test --timeout=10s fixtures\esm\
{"v":0,"ev":"report","total":10,"passed":10,"failed":0,"timeouts":0,"killed":0,...}
```

## 5. Files changed

| file | change |
| --- | --- |
| `rust/src/native.rs` | `hkdf`, `rsaCrypt`, `x509PublicKey`, `x509CheckPrivateKey`, `x509Verify`; EC `namedCurve` now reports OpenSSL's short name (`prime256v1`, not `P-256`) |
| `rust/src/js/prelude.js` | the crypto module: `KeyObject` exactness, `create*Key`, `sign`/`verify` options, `generateKeyPair`, `hkdf`, RSA encryption, `constants`, `getCipherInfo`, `getFips`/`setFips`/`setEngine`/`secureHeapUsed`, `generateKey`, `randomFill`, the class names, `Certificate`, `X509Certificate` extras, `webcrypto` + `subtle` |
| `rust/src/module.rs` | the `node:crypto` ESM shim now names all 67 exports |
| `rust/Cargo.toml` | `sha1 = "0.10"` — `publicEncrypt`'s default OAEP hash is SHA-1 |
| `Cargo.lock` | written by cargo, additive only |
| `fixtures/crypto/{exports,keyobject,surface,keypair-async,x509,webcrypto}.mjs` | new |

## 6. Decisions worth a look

1. **`generateKeyPair` is callback-only, as in Node.** The brief asked for
   "callback and promise"; Node 22.23.2 throws
   `ERR_INVALID_ARG_TYPE: The "callback" argument must be of type function` when
   the callback is missing, so returning a Promise instead would be a silent
   behaviour change for code written against Node. The promise form is
   `promisify(generateKeyPair)`, which Node makes resolve with **both** keys via
   `customPromisifyArgs`; that shape is reproduced through
   `Symbol.for('nodejs.util.promisify.custom')`, and `keypair-async.mjs` proves
   it works.
2. **`globalThis.crypto` is still the module object**, not
   `crypto.webcrypto`. Everything a caller does with the global
   (`getRandomValues`, `randomUUID`, `subtle`) works, because the module object
   now carries all three, but `globalThis.crypto === crypto.webcrypto` is false
   where Node says true. Changing it is a one-line edit in `prelude.js`; it was
   left alone because other parts of the runtime read `G.crypto` and that is
   outside this lane's fixtures.
3. **`constants.defaultCipherList` is this build's cipher list**, not Node's
   string. Node's names ciphers this runtime does not have; copying it would be
   a lie a caller could act on.
4. **`cert.verify()` refuses a private key**, as Node does
   (`ERR_INVALID_ARG_VALUE: The argument 'pkey' is invalid`), even though the
   native could answer.
