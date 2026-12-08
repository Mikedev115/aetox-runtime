// The path rules Vite reads its own install directory, its config file and
// every asset filename through. One line per expression, so `node` and this
// runtime can be run on the same file and diffed: any line that differs is a
// path Vite would build differently on one of them (verify/vite.ps1 -Path does
// exactly that, and fails on the first difference).
import path from "node:path";

const cases = [
  ["sep", () => path.sep],
  ["delimiter", () => path.delimiter],
  ["win32.sep", () => path.win32.sep],
  ["posix.sep", () => path.posix.sep],
  ["join a,b,c", () => path.join("a", "b", "c.txt")],
  ["join a,b,..,c", () => path.join("a", "b", "..", "c")],
  ["join with slash", () => path.join("a/", "/b")],
  ["resolve one arg", () => path.resolve("D:/x/y")],
  ["resolve two abs", () => path.resolve("D:/x", "y")],
  ["resolve dotdot", () => path.resolve("D:/x/y/z.js", "../../")],
  ["resolve cp", () => path.resolve("D:/x/y/z.js", "../../..")],
  ["resolve empty", () => path.resolve()],
  ["dirname drive", () => path.dirname("D:/x/y")],
  ["dirname root", () => path.dirname("D:/")],
  ["dirname rel", () => path.dirname("x/y")],
  ["dirname none", () => path.dirname("y")],
  ["basename", () => path.basename("D:/x/y/z.js")],
  ["basename ext", () => path.basename("D:/x/y/z.js", ".js")],
  ["extname", () => path.extname("D:/x/y/z.js")],
  ["extname none", () => path.extname("D:/x/y")],
  ["extname dotfile", () => path.extname("D:/x/.gitignore")],
  ["isAbsolute drive", () => path.isAbsolute("D:/x")],
  ["isAbsolute drive-rel", () => path.isAbsolute("D:x")],
  ["isAbsolute rel", () => path.isAbsolute("x/y")],
  ["normalize drive", () => path.normalize("D:/x/../y")],
  ["normalize drive sep", () => path.normalize("D:\\x\\y")],
  ["normalize mixed", () => path.normalize("a\\b/../c")],
  ["relative sibling", () => path.relative("D:/x/a", "D:/x/b/c")],
  ["relative same", () => path.relative("D:/x/a", "D:/x/a")],
  ["relative up", () => path.relative("D:/x/a/b", "D:/x")],
  ["parse", () => JSON.stringify(path.parse("D:/x/y/z.js"))],
  ["parse rel", () => JSON.stringify(path.parse("x/y.js"))],
  ["format", () => path.format({ dir: "D:/x", name: "y", ext: ".js" })],
  ["posix join", () => path.posix.join("a", "b", "..", "c")],
  ["posix resolve", () => path.posix.resolve("/a", "b")],
  ["win32 join", () => path.win32.join("a", "b", "..", "c")],
  ["win32 dirname", () => path.win32.dirname("D:/x/y")],
  ["win32 parse", () => JSON.stringify(path.win32.parse("D:\\x\\y.js"))],
];

for (const [name, fn] of cases) {
  let out;
  try {
    out = JSON.stringify(fn());
  } catch (e) {
    out = "THREW " + (e && e.message);
  }
  console.log(name + " = " + out);
}
