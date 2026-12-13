package bundle

import (
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
)

// An ES module has no __dirname and no __filename: they are CommonJS's, and on
// this runtime a CommonJS file gets them from the wrapper the host builds
// around it (rust/src/module.rs, `(function (exports, require, module,
// __filename, __dirname) {...})`). A test file bundled as a module therefore
// saw neither, while a vitest test that reads __dirname for a fixture path
// expected it — the same file, run by Node, had it.
//
// So a test entry build declares them, once at the top of each module that
// mentions one, as the module's own absolute path with forward slashes. That
// spelling is the one every reader agrees on: the page's node:path shim splits
// on '/' alone (internal/browser/fsbridge.go), and 'D:/x' is absolute both to
// that shim's isAbsolute and to filepath.IsAbs on Windows. On a POSIX path the
// conversion is nothing.

// dirnameDecl finds a declaration of either name. A module that declares one
// keeps its own: a header here and the file's own declaration would be one
// identifier declared twice in one scope, and V8 refuses to compile that at
// all — a syntax error in the file the person wrote, which is worse than the
// name being missing. Only the words that declare a binding count; an
// assignment or a use is not a declaration and must not stop the injection.
var dirnameDecl = regexp.MustCompile(`\b(?:const|let|var|function|class)\s*\*?\s*(__dirname|__filename)\b`)

// dirnameHeader returns the declarations the module at file needs, one per
// line, or "" when it needs none. It answers "" for a file that mentions
// neither name — esbuild then reads the file as it always did — and for a file
// under node_modules, which ships the code it ships: this is for the project's
// own test files, not for every dependency in its graph.
func dirnameHeader(src, file string) string {
	if !strings.Contains(src, "__dirname") && !strings.Contains(src, "__filename") {
		return ""
	}
	if strings.Contains(filepath.ToSlash(file), "/node_modules/") {
		return ""
	}
	declared := map[string]bool{}
	for _, m := range dirnameDecl.FindAllStringSubmatch(src, -1) {
		declared[m[1]] = true
	}
	abs := file
	if a, err := filepath.Abs(abs); err == nil {
		abs = a
	}
	abs = filepath.ToSlash(abs)
	dir := filepath.ToSlash(filepath.Dir(abs))
	var b strings.Builder
	for _, name := range []string{"__dirname", "__filename"} {
		if declared[name] || !strings.Contains(src, name) {
			continue
		}
		val := abs
		if name == "__dirname" {
			val = dir
		}
		b.WriteString("var " + name + " = " + strconv.Quote(val) + ";\n")
	}
	return b.String()
}
