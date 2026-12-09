// `path/posix` is `path.posix` itself, not a copy: a package that patches one
// expects the other to see it, and the separator rules are the POSIX ones on
// every platform.
import posix from "node:path/posix";
import path from "node:path";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));
const tries = (f) => {
  try {
    return f();
  } catch (e) {
    return e.name;
  }
};

say("same object as path.posix", posix === path.posix);
say("sep", posix.sep);
say("delimiter", posix.delimiter);
say("join", posix.join("a", "b", "..", "c"));
say("join absolute", posix.join("/a", "b"));
say("normalize", posix.normalize("/a//b/../c"));
say("dirname", posix.dirname("/a/b/c.txt"));
say("basename", posix.basename("/a/b/c.txt"));
say("basename with ext", posix.basename("/a/b/c.txt", ".txt"));
say("extname", posix.extname("/a/b/c.txt"));
say("extname none", posix.extname("/a/b/c"));
say("isAbsolute", [posix.isAbsolute("/a"), posix.isAbsolute("a")]);
say("isAbsolute drive", posix.isAbsolute("C:\\a"));
say("resolve from root", posix.resolve("/a", "b"));
say("relative", posix.relative("/a/b", "/a/c"));
say("parse", posix.parse("/a/b/c.txt"));
say("format", posix.format({ dir: "/a", name: "b", ext: ".txt" }));
say("toNamespacedPath", posix.toNamespacedPath("/a/b"));
say("win32 reachable", posix.win32.sep);
say("backslash is a name", tries(() => posix.basename("a\\b")));
