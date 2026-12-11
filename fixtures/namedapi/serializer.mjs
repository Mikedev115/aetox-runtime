// `Serializer` and `Deserializer` are V8's own value serializer behind the
// bridge, so a roundtrip is the same bytes on both sides: node writes a header
// and one value, and reads them back. Both runtimes print the one line, or the
// class is present and not working.
import { Serializer, Deserializer } from 'node:v8';

const ser = new Serializer();
ser.writeHeader();
ser.writeValue({ a: 1 });
const buf = ser.releaseBuffer();

const de = new Deserializer(buf);
de.readHeader();
const value = de.readValue();
console.log('serializer:', JSON.stringify(value));
