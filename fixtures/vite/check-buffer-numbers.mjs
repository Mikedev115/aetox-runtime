const b = Buffer.alloc(8);
b.writeUInt16BE(0x1234, 0);
b.writeUInt32LE(0xdeadbeef, 2);
console.log("be16", b.readUInt16BE(0).toString(16));
console.log("le32", b.readUInt32LE(2).toString(16));
console.log("readUint8", b.readUint8(0).toString(16));
console.log("var", b.readUIntBE(0, 3).toString(16));
const f = Buffer.alloc(4); f.writeFloatLE(1.5, 0); console.log("float", f.readFloatLE(0));
const g = Buffer.alloc(8); g.writeBigUInt64LE(9n, 0); console.log("bigint", g.readBigUInt64LE(0));
try { b.readUInt16BE(7) } catch (e) { console.log("range", e.code) }
