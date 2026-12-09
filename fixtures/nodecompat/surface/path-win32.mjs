// `path/win32` is `path.win32`: drive letters, backslashes and the namespace
// prefix, on any platform.
import win32 from "node:path/win32";
import path from "node:path";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("same object as path.win32", win32 === path.win32);
say("sep", win32.sep);
say("delimiter", win32.delimiter);
say("join", win32.join("a", "b", "..", "c"));
say("normalize", win32.normalize("C:\\a\\\\b\\..\\c"));
say("dirname", win32.dirname("C:\\a\\b\\c.txt"));
say("basename", win32.basename("C:\\a\\b\\c.txt"));
say("extname", win32.extname("C:\\a\\b\\c.txt"));
say("isAbsolute drive", win32.isAbsolute("C:\\a"));
say("isAbsolute unix root", win32.isAbsolute("/a"));
say("parse root", win32.parse("C:\\a\\b\\c.txt").root);
say("parse dir", win32.parse("C:\\a\\b\\c.txt").dir);
say("format", win32.format({ dir: "C:\\a", name: "b", ext: ".txt" }));
say("toNamespacedPath is a function", typeof win32.toNamespacedPath);
say("relative", win32.relative("C:\\a\\b", "C:\\a\\c"));
say("posix reachable", win32.posix.sep);
