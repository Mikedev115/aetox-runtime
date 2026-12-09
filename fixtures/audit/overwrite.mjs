// A job that tries to write the audit log itself, with `--allow-fs=*` — the
// broadest fs grant there is. It must still be refused: the host holds that fd,
// and a log the job can rewrite is not evidence. Exactly one more decision
// (this one, `deny`, `rule:""`) reaches the file.
import fs from "node:fs";

const log = process.argv[2];
if (!log) {
  throw new Error("usage: overwrite.mjs <audit-path>");
}

let named = "";
try {
  fs.writeFileSync(log, '{"forged":true}\n', { flag: "a" });
  named = "(no error)";
} catch (e) {
  named = String(e && e.message);
}

// The message itself goes out: the runner looks for `denied: fs` in it, and a
// bare "named" would only say that this fixture agrees with itself.
console.log("audit-write:", named);
