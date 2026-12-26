// A class made from zlib's (archiver, exceljs) finds its own methods used.
const zlib = require('zlib')
class Counted extends zlib.DeflateRaw {
  constructor() { super(); this.raw = 0; this.packed = 0 }
  push(c, e) { if (c) this.packed += c.length; return super.push(c, e) }
  _transform(c, e, cb) { this.raw += c.length; super._transform(c, e, cb) }
}
const z = new Counted(), out = []
z.on('data', (d) => out.push(d)).on('end', () => console.log(z.raw, z.packed > 0, zlib.inflateRawSync(Buffer.concat(out)).toString()))
z.write('ภาษา'); z.end('ไทย')
console.log(this === module.exports, require.main === module)
