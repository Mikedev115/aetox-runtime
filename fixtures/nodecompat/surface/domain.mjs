// The error domain: the names, the stack it keeps, and the routing of an error
// through `intercept`/`bind`. `run` is checked for the value it returns and for
// what `active` is inside it — a throw inside `run` is not caught by `run` in
// Node either, so that case is not asked here.
import domain from "node:domain";
import { EventEmitter } from "node:events";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("keys", Object.keys(domain).sort());
say("create is createDomain", domain.create === domain.createDomain);
say("active outside", domain.active);
say("_stack outside", domain._stack.length);

const d = domain.create();
say("is Domain", d instanceof domain.Domain);
say("members at start", d.members.length);

say("run returns", d.run(() => 42));
say("active inside run", d.run(() => domain.active === d));
say("_stack inside run", d.run(() => domain._stack.length));

const heard = [];
d.on("error", (e) => heard.push(e.message));
const intercepted = d.intercept((value) => "ok:" + value);
say("intercept no error", intercepted(null, 7));
say("intercept error", intercepted(new Error("second")));
say("heard by domain", heard);

const bound = d.bind(() => domain.active === d);
say("bind runs inside", bound());

const ee = new EventEmitter();
d.add(ee);
say("members after add", d.members.length);
d.remove(ee);
say("members after remove", d.members.length);
