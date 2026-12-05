const enc = new TextEncoder();
const bytes = enc.encode('héllo');
console.log('api text: encode-len=' + bytes.length);
console.log('api text: encode-hex=' + Buffer.from(bytes).toString('hex'));
console.log('api text: encoding=' + enc.encoding);
const dec = new TextDecoder();
console.log('api text: decode=' + dec.decode(bytes));
console.log('api text: dec-encoding=' + dec.encoding);
