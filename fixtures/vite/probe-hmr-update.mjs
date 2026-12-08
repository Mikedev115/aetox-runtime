// What the HMR server sends a connected client when a file is edited: the
// `update` payload Vite pushes after its watcher sees the change. This runs
// against the dev server with nothing else attached, so the message it prints is
// the server's own answer to the edit.
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const WebSocket = require("D:/Aetox/Aetox/desktop/frontend/node_modules/ws");

const url = process.argv[2] ?? "ws://localhost:5198/";
const out = process.argv[3];
const fs = require("node:fs");
const log = (s) => {
  console.log(s);
  if (out) fs.appendFileSync(out, s + "\n");
};

const c = new WebSocket(url, "vite-hmr");
c.on("open", () => log("open"));
c.on("message", (m) => log("message " + m.toString()));
c.on("error", (e) => log("error " + e.message));
setTimeout(() => {
  log("done");
  process.exit(0);
}, 25000);
