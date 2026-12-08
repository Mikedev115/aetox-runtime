// The asymmetric half of `node:crypto`: a key pair from each family, a
// signature over the same message checked back, and a certificate's subject
// read from the DER inside it. The certificate is self-signed, generated once
// and embedded; nothing here writes key material anywhere.
import { generateKeyPairSync, createSign, createVerify, X509Certificate } from 'node:crypto';

const rsa = generateKeyPairSync('rsa', {
  modulusLength: 2048,
  publicKeyEncoding: { type: 'spki', format: 'pem' },
  privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
});
const rsaSign = createSign('RSA-SHA256');
rsaSign.update('the message');
const rsaSig = rsaSign.sign(rsa.privateKey, 'base64');
const rsaVerify = createVerify('RSA-SHA256');
rsaVerify.update('the message');
console.log('sign/verify: ' + rsaVerify.verify(rsa.publicKey, rsaSig, 'base64'));

const ec = generateKeyPairSync('ec', {
  namedCurve: 'P-256',
  publicKeyEncoding: { type: 'spki', format: 'pem' },
  privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
});
const ecSign = createSign('sha256');
ecSign.update('the message');
const ecSig = ecSign.sign(ec.privateKey);
const ecVerify = createVerify('sha256');
ecVerify.update('the message');
console.log('ec: ' + ecVerify.verify(ec.publicKey, ecSig));

const CERT = `-----BEGIN CERTIFICATE-----
MIIDGzCCAgOgAwIBAgIQEvtRTWdQeLZDCfDsi1y8YDANBgkqhkiG9w0BAQsFADAV
MRMwEQYDVQQDDApBZXRveCBUZXN0MB4XDTI2MTIwODA4MjEzMVoXDTM2MTIwODA4
MzEzMFowFTETMBEGA1UEAwwKQWV0b3ggVGVzdDCCASIwDQYJKoZIhvcNAQEBBQAD
ggEPADCCAQoCggEBAL6tg/k6Xc2iHfHBZwabmykw8lYK9unox5qJ9ckcXc+/or0k
/OakaDJEVduKDFPQdwHK2AroJX5txai7cAC9FbpLjshMqgW3iRnElf/C6jukSGlN
yoa5D9c2nUnU8pMcUwF833EnqX7xMoLXvu1TpaBfDXpaOMOStaesvvRa09XXDNRn
Ft37Dcedv7qpQJqF9wRAZVqWFU44WoaH2NC1FvkCMUoFDez4V7lGkXpctWUzhkll
jub1RypUDn1ftN9qJJoUTJjkE0m+hNn0OHb9lJ4wQgf3jGDU/AEMKQG5VvbIuMsR
wB0GEXc1n+P+1gEz9OpJuxdpVsycnosu8KV4hi0CAwEAAaNnMGUwDgYDVR0PAQH/
BAQDAgWgMB0GA1UdJQQWMBQGCCsGAQUFBwMCBggrBgEFBQcDATAVBgNVHREEDjAM
ggphZXRveC50ZXN0MB0GA1UdDgQWBBTe3scneiAifV8gMXl6UVxbcIH4YTANBgkq
hkiG9w0BAQsFAAOCAQEAukDBPizw0xa6mWemikWhvqnMQa6+PUazVYgYByiCm2Lw
LgcdNEITzCrSWQm8vYlPEgxwJkkvFG0dwbFArl3AjeInT9Vb2F1Uck/BmAfTzwow
pa2RD6Pm+37cphndkuNOWzAcvV3DHhGGMsxjTB5TwB4KEeWRF713oFXhu97fzLsr
A8m7DujLzU1vHQwRaYTQWprImojGvVl/HTrr4EmIe33mzy2AVuGz5BtLVJt4OEhg
kpgd6JLawUaxJXKQwPJ8fP9S2/zRrFPMLp0M09opjZx+drR3b9Df653MqtSTOIBH
bSh0PiRr3szzMxEjqg0lv6uLVFrfmgFnmRK9bWWx0g==
-----END CERTIFICATE-----
`;

const cert = new X509Certificate(CERT);
console.log('x509: ' + cert.subject);