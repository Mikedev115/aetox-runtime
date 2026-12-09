// `dns/promises` is the same object `dns.promises` is, with the promise API on
// it: the names, the error strings, and a lookup that answers without leaving
// the process for a literal address.
import dnsPromises from "node:dns/promises";
import dns from "node:dns";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("same object as dns.promises", dnsPromises === dns.promises);
say("count", Object.keys(dnsPromises).length);
say("keys", Object.keys(dnsPromises).sort());
say("NODATA", dnsPromises.NODATA);
say("NOTFOUND", dnsPromises.NOTFOUND);
say("TIMEOUT", dnsPromises.TIMEOUT);
say("CANCELLED", dnsPromises.CANCELLED);
say("lookup of a literal", await dnsPromises.lookup("127.0.0.1"));
say("lookup of ::1", await dnsPromises.lookup("::1"));
say("lookup of localhost", await dnsPromises.lookup("localhost", { family: 4 }));
say("getServers", Array.isArray(dnsPromises.getServers()));
say("default order", dnsPromises.getDefaultResultOrder());
say("Resolver is a function", typeof dnsPromises.Resolver);

let rejected = null;
try {
  await dnsPromises.resolve4("example.invalid");
} catch (e) {
  rejected = typeof e.message === "string" && e.message.length > 0;
}
say("resolve4 rejects", rejected);
