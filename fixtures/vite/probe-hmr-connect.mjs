// A client from *node* against the dev server this runtime is running: if the
// browser's HMR socket cannot connect but node's can, the difference is in what
// the two clients send; if neither can, the server side of the upgrade is where
// it stops.
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const WebSocket = require("D:/Aetox/Aetox/desktop/frontend/node_modules/ws");

const url = process.argv[2] ?? "ws://localhost:5198/";
console.log("connecting to " + url);
const c = new WebSocket(url, "vite-hmr");
const done = (msg) => {
  console.log(msg);
  process.exit(0);
};
c.on("open", () => console.log("open"));
c.on("message", (m) => done("message " + m.toString().slice(0, 120)));
c.on("error", (e) => done("error " + e.message));
c.on("unexpected-response", (req, res) => done("unexpected-response " + res.statusCode));
setTimeout(() => done("no message in 5s (open means the handshake worked)"), 5000);
