// `X509Certificate` beyond its fields: the subject's public key, the extended
// key usages, the subject alternative names, and the two questions a caller
// asks a certificate. The certificate and its private key were generated once
// with a 2048-bit RSA key and are embedded here; nothing writes key material.
import { X509Certificate, createPrivateKey, createPublicKey, generateKeyPairSync } from 'node:crypto';

const CERT = `-----BEGIN CERTIFICATE-----
MIIC5TCCAc2gAwIBAgIJAOOeglxLUIpDMA0GCSqGSIb3DQEBCwUAMBUxEzARBgNVBAMTCkFldG94
IFRlc3QwHhcNMjYwMTAxMDAwMDAwWhcNMzYwMTAxMDAwMDAwWjAVMRMwEQYDVQQDEwpBZXRveCBU
ZXN0MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA4XvJsV9Wp0BjaeQW80Lx+yQf0sQl
XXB7CMrIuqNwmiA2JVS8Vdwp3/WB9fBIklBAWk7UkpAGf5uSUcOZ70yeXbbfuoX/orgIY5enyIrd
272mOUZwKqypDkbw6iTKOMIkAFN765oWOFL43wsOPoRKTzS+3Lr+RETWSqVvYzOoet6SsbXq9Okz
XpIgVj61tw3oLbCKrsPkDQEJI00Wz53wh3++IHSPsKvIP6F2vfX4KasHVeRMY54ZZeJyzg86Cpd2
BVJP1J2h6ETyM9ohtLoeWRtPIdNgtdsDcd7R+4WwnRHVIvFo1zlXIIoBxW1PDtYXYWihCVu8u15g
QvsJgF1yfQIDAQABozgwNjAVBgNVHREEDjAMggphZXRveC50ZXN0MB0GA1UdJQQWMBQGCCsGAQUF
BwMBBggrBgEFBQcDAjANBgkqhkiG9w0BAQsFAAOCAQEAgRiDfjTIa6Lk04YXsUd8ZUbmVw3WF9wB
/deJdBeP6+exBoTgCrBd2h8i43FuSieK2axeTegOoDA+8WkM0U+LwgA5ll0ALCpeIWjg01UCw0ls
3AtgstyGCEs2HmsS2yKg+MJ+QjMQ1aca+EodA3MFnq+1cRouxzkRuCOA33yrearN6yap4BOVQYIw
swUpp6WNsDX7GopWbXoGPyYFMzzD6MyEEwm1CIsWbGFp3aivz4QdvANYEwKTU9qN0UZoDSZJat7m
//RKv0HJKf9niQXkWlso/OtMQUxIy0BCfaKg6pyDSoVFDAjsK6XaJMll+0aih4lbnlrbNdcet0fN
uS3SjQ==
-----END CERTIFICATE-----`;
const KEY = `-----BEGIN PRIVATE KEY-----
MIIEwAIBADANBgkqhkiG9w0BAQEFAASCBKowggSmAgEAAoIBAQDhe8mxX1anQGNp
5BbzQvH7JB/SxCVdcHsIysi6o3CaIDYlVLxV3Cnf9YH18EiSUEBaTtSSkAZ/m5JR
w5nvTJ5dtt+6hf+iuAhjl6fIit3bvaY5RnAqrKkORvDqJMo4wiQAU3vrmhY4Uvjf
Cw4+hEpPNL7cuv5ERNZKpW9jM6h63pKxter06TNekiBWPrW3DegtsIquw+QNAQkj
TRbPnfCHf74gdI+wq8g/oXa99fgpqwdV5Exjnhll4nLODzoKl3YFUk/UnaHoRPIz
2iG0uh5ZG08h02C12wNx3tH7hbCdEdUi8WjXOVcgigHFbU8O1hdhaKEJW7y7XmBC
+wmAXXJ9AgMBAAECggEBAMeRvYk83cA4cATn+Rwjk3L5nST5sCyMgojcml7+i4oO
mn3eCrdfnrx3WihoHINLfjmv7dsumGHXOuEdY6B2SvCdDFXVhdXqVpp3PuxzZDu6
FmY5HsvWd+aICXDjUQx9YEndmh+ECMifP2CCM4BHrFGAWLGa27NmzdfRps3Bigv8
S1c8YqqL2cidsECVIWJvRFkoe0dGzIgpFVFx75ZYujkaivdkuyQ3leKSpKAKL6YD
MKpvabo54EOfd/gcKP5vXn89Vgh5tgCKTFHgxGD7mTKles0J+4oTG+eJH8qfUxRy
47Lxgeltm4gK2sGOOBOF7n5XdJxpA3d5WDgNzmWUmm0CgYEA5cQKDNTYSo5/9VBc
evkHY2Wp4wqU406tDjq14C7PECPlo+mLdlGnVeRc0VeSHxoGkaNzOELHjx/C0Mj+
BBZZ+Bdl70HgUmEJuFbki2ihy/Ow2gPSVGuk2qlpfvWx93bV1HSrh/+kWTVZuzLP
UBrhE+c7jgUJM7BW0//j1EhKErMCgYEA+zqUqHDYzN1v5pQeE1LXxdQp471myO1e
LosMGjxE6SVh+OlCBKejCa7TMIsDa62fCX6729h6PGEgQcmFWWimtBw0AFXM22SB
WxPjZfZwiU6HgS1A3ikgMZ/qo+QOGuzTKVDXESSN1V/Nbwvbrw29fia5G4/VADG6
JHT0CjIFPg8CgYEAwuAH6iQoouvD6avUFFTdCFf0xGV4LGbRbo0rL05kPvtDTUfL
Cnps4/PBKakNfSWUxreMBP7WxTSaBn1CvPK8MiieQ1RrT1OQa/H++6KuAA7bQ74U
CZgXBYLEwHLhE9ONvxmJVtrjaOpQBe8tWHLDzh7EK0toJ5f7vOl/MdBySvMCgYEA
jaqvAX0BBCUqYL/NZeAlRK0rIf0/5LXVkjFelby+ryohYRdH3xAY4/DtrkX1m9bA
A76veH1OEJZEdlSJGa3ls1LkD/xSFLVMLGu+o1SgiQz7ZGB8X8qZGOKwkdKcEZrS
SE4JuOUABf6L/b6WFtSMsoJrh5tH5WAlM0GwC7/BLQkCgYEAs1S48Dv/3HUR16Gg
PV2jZDw30T9Mg+KHJ9nmSmnj5iPFm6HHnS49OcAznGXIgM1nMiDqOh0HEtChujIN
5IsctAVZXQOHPXn62Js6NWlkuyUK50RGa/Tr2j4ItYE38e8Ib7XdgchiU9wYlYKo
sU00m/WPKogRg2viEzXG/VXyHWg=
-----END PRIVATE KEY-----`;

const cert = new X509Certificate(CERT);
const key = createPrivateKey(KEY);
const code = (fn) => {
  try {
    fn();
    return 'no error';
  } catch (e) {
    return (e.constructor && e.constructor.name) + ' ' + e.code;
  }
};

console.log('subject: ' + cert.subject);
console.log('keyUsage: ' + JSON.stringify(cert.keyUsage));
console.log('subjectAltName: ' + cert.subjectAltName);
console.log('checkPrivateKey own: ' + cert.checkPrivateKey(key));
console.log('verify own public key: ' + cert.verify(cert.publicKey));
console.log('verify private key: ' + code(() => cert.verify(key)));
console.log('publicKey: ' + cert.publicKey.type + ' ' + cert.publicKey.asymmetricKeyType);
console.log('publicKey equals created: ' + cert.publicKey.equals(createPublicKey(key)));
console.log('toString head: ' + cert.toString().split('\n')[0]);
console.log('validFromDate is Date: ' + (cert.validFromDate instanceof Date));
console.log('toJSON is the pem: ' + (cert.toJSON().split('\n')[0]));

const other = generateKeyPairSync('rsa', { modulusLength: 2048 });
console.log('checkPrivateKey other: ' + cert.checkPrivateKey(other.privateKey));
console.log('verify other: ' + cert.verify(other.publicKey));

