// Keys: made, written, read back, and what they sign.
const c = require('crypto')
const t = (n, f) => { try { console.log(n, f()) } catch (e) { console.log(n, 'ERR', e.name) } }
const ed = c.createPrivateKey('-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g\n-----END PRIVATE KEY-----\n')
const pub = c.createPublicKey(ed)
t('ed25519 sign', () => c.sign(null, Buffer.from('ใบอนุญาต'), ed).toString('base64'))
t('ed25519 public', () => pub.export({ type: 'spki', format: 'pem' }))
t('ed25519 type', () => [ed.asymmetricKeyType, pub.type, ed.export({ type: 'pkcs8', format: 'der' }).length])
t('ed25519 verify', () => [c.verify(null, Buffer.from('a'), pub, c.sign(null, Buffer.from('a'), ed)), c.verify(null, Buffer.from('b'), pub, c.sign(null, Buffer.from('a'), ed))])
const pair = c.generateKeyPairSync('ed25519')
t('ed25519 made', () => c.verify(null, Buffer.from('x'), pair.publicKey, c.sign(null, Buffer.from('x'), pair.privateKey)))
const rsa = c.generateKeyPairSync('rsa', { modulusLength: 1024 })
const pss = { padding: c.constants.RSA_PKCS1_PSS_PADDING, saltLength: 32 }
const sig = c.sign('sha256', Buffer.from('m'), { key: rsa.privateKey, ...pss })
t('pss', () => [c.verify('sha256', Buffer.from('m'), { key: rsa.publicKey, ...pss }, sig), c.verify('sha256', Buffer.from('m'), rsa.publicKey, sig)])
t('hash stream', () => c.createHash('sha256').update('ก').update(Buffer.from('ข')).digest('hex'))
const { Readable, pipeline } = require("stream")
const key = Buffer.alloc(32, 1), iv = Buffer.alloc(16, 2), out = []
pipeline(Readable.from([Buffer.from("ลับ")]), c.createCipheriv("aes-256-cbc", key, iv), c.createDecipheriv("aes-256-cbc", key, iv), async (s) => { for await (const d of s) out.push(d) }, (e) => console.log("ciphered", e, Buffer.concat(out).toString()))
Readable.from([Buffer.from('ก'), Buffer.from('ข')]).pipe(c.createHash('sha1')).on('data', (d) => console.log('piped', d.toString('hex')))
