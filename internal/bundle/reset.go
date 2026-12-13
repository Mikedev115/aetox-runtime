package bundle

// The bundle's own seam for `vi.resetModules`.
//
// esbuild wraps every ES module of a bundle in one helper:
//
//	var __esm = (fn, res, err) => function __init() {
//	  if (err) throw err[0];
//	  try {
//	    return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
//	  } catch (e) {
//	    throw err = [e], e;
//	  }
//	};
//
// `fn = 0` is the whole of "this module has run": the initializer is called once
// and dropped, so a second `import()` of the same file inside one test — which
// esbuild turns into `Promise.resolve().then(() => (init_state(), state_exports))`
// — hands back the module scope that was built the first time. A bundled file
// cannot follow vitest there, and the host's module table cannot help: the
// bundle keeps its own closure table inside the realm, and `rust/src/module.rs`
// never sees these modules.
//
// So the helper is replaced with one that keeps the initializer and records an
// arm for it. `vi.resetModules()` calls every arm (`rust/src/js/vitest.js`), and
// the next `init_x()` runs that file's top level again. Nothing changes until a
// reset is asked for: `res` is still the exports object esbuild's own identity
// for the module, so a re-run updates what its getters answer rather than
// handing out a second object.
//
// The patch is applied to the bytes esbuild just produced, before they are
// written, and never to a file on disk. That is the whole cost of it: one scan
// of bytes already in memory. The first shape of this wrote the bundle, read it
// back and rewrote it — two extra passes over ~7 MB per test file — and on a
// machine whose virus scanner sits in the write path that was ~1 s a file, 320 s
// over the corpus (docs/notes/2026-12-14-reset-modules.md, §6).
//
// One module is left alone, and it is the case the arm above would break: a
// module whose own initializer another module called has already been built on.
// esbuild keeps one instance per module, so re-running it in place would hand
// the test a different object than the components already mounted on it — the
// avatarSettings suite went from one failing test to ten that way, every later
// render reading a store the re-run had replaced. vitest does not face this
// because the modules that already imported the file keep their namespace while
// the re-import gets a second one; a bundle has only the one. So the arm records
// whether the initializer was ever reached from inside another module's body
// (`init_a()` calling `init_b()`), and does nothing for such a module.

import (
	"bytes"
	"fmt"
	"regexp"
)

// esmHead is the start of esbuild's module initializer helper, under whatever
// name it gave it (`__esm`, or `__esm2` when the entry already declared one).
// The name is read from the bytes; everything after it has to be exactly the
// body esbuild writes, or this patch does not know the output and says so.
var esmHead = []byte("var __esm")

// esmPrefix is what esmHead opens with, so the helper's own name starts after
// it: a name is read from the bytes and handed to helperWithArm unchanged.
const esmPrefix = "var "

// esmBody is the rest of the helper, from the name to its closing `};`.
var esmBody = []byte(` = (fn, res, err) => function __init() {
  if (err) throw err[0];
  try {
    return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
  } catch (e) {
    throw err = [e], e;
  }
};`)

// resetMarker is the one name the patched helper adds to the global object the
// page and the host share with the shim: the list of this bundle's arm lists.
const resetMarker = "__aetoxBundleInits"

// helperWithArm is esbuild's helper, keeping `fn` so the initializer can be put
// back.
//
// The arms are collected into a list of this bundle's own and registered with
// the shim once, at the top of the bundle, rather than reached through
// `globalThis` once per module: a bundle holds hundreds of modules and only ever
// needs one name on the global object. What a module pays at load is the closure
// it always paid plus one push into a local array; what an initializer pays is
// one read of `__aetoxCur` per call, and nothing while no initializer is
// running.
func helperWithArm(name string) string {
	return "var __aetoxArms = [];\n" +
		"var __aetoxCur = null;\n" +
		"var " + name + ` = (fn, res, err) => {
  var first = fn;
  var used = false;
  var init = function __init() {
    if (__aetoxCur && __aetoxCur !== init) used = true;
    if (err) throw err[0];
    var prev = __aetoxCur;
    __aetoxCur = init;
    try {
      return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
    } catch (e) {
      throw err = [e], e;
    } finally {
      __aetoxCur = prev;
    }
  };
  var arm = function () {
    if (used) return false;
    fn = first;
    err = void 0;
    return true;
  };
  __aetoxArms.push(arm);
  return init;
};
(globalThis.` + resetMarker + ` || (globalThis.` + resetMarker + ` = [])).push(__aetoxArms);`
}

// armResets returns src with esbuild's module helper armed, and src itself when
// it holds none — a plain script, or a CSS output. Nothing is read or written
// here: the caller owns the bytes and writes them once (entry.go).
//
// The search is a byte scan for the one literal esbuild emits, not a regular
// expression over every line of a multi-megabyte bundle: the pattern this
// replaced cost ~150 ms per bundle, 2.9 s over a 20-file build, for a match that
// is at a fixed offset from a nine-byte needle. A file that carries the needle
// in a string is not mistaken for a helper — the body has to follow exactly.
func armResets(src []byte) ([]byte, error) {
	start, end := findEsm(src, 0)
	if start < 0 {
		// A bundle of plain top-level modules has no helper to arm, and still has
		// namespaces to make redefinable for vi.spyOn.
		return configurableExports(src), nil
	}
	// The one place the patch writes. Everything outside the helper is left
	// byte for byte as esbuild wrote it.
	out := make([]byte, 0, len(src)+512)
	out = append(out, src[:start]...)
	out = append(out, helperWithArm(string(src[start+len(esmPrefix):end]))...)
	out = append(out, src[end+len(esmBody):]...)
	if again, _ := findEsm(out, 0); again >= 0 {
		// Only the armed helper may carry the name now; a second one left
		// behind is an output this patch does not understand, and silence
		// would leave `vi.resetModules` resetting nothing.
		return nil, fmt.Errorf("esbuild's module helper was not in the shape this patch knows")
	}
	return configurableExports(out), nil
}

// exportBody is esbuild's namespace-property definition, from its `__export`
// helper. A module namespace answers each name through one of these getters.
// The loop variable is renamed when the bundle already binds `name`, so the
// identifier is matched rather than spelled.
var exportBody = regexp.MustCompile(`\{ get: all\[([A-Za-z_$][A-Za-z0-9_$]*)\], enumerable: true \}`)

// exportBodyConfigurable is the same definition with the property redefinable.
const exportBodyConfigurable = "{ get: all[$1], enumerable: true, configurable: true }"

// configurableExports makes a bundle's module-namespace properties redefinable.
//
// vitest lets a test spy on a namespace (`vi.spyOn(workbench, 'openFileTab')`)
// because vite builds the namespace itself and its getters are configurable.
// esbuild's `__export` writes them non-configurable, so `Object.defineProperty`
// — which is how @vitest/spy replaces a property — throws "Cannot redefine
// property", and an assignment throws "which has only a getter". Making them
// configurable changes nothing else: reading, enumerating and calling through
// the namespace are untouched, and only a test that redefines a name can tell.
func configurableExports(src []byte) []byte {
	if !exportBody.Match(src) {
		return src
	}
	return exportBody.ReplaceAll(src, []byte(exportBodyConfigurable))
}

// findEsm is the start of the first helper in src at or after from, and the
// offset just past its name; (-1, 0) when there is none. A file that carries
// `var __esm` in a string is not mistaken for one — the body has to follow
// exactly.
func findEsm(src []byte, from int) (start, nameEnd int) {
	for {
		i := bytes.Index(src[from:], esmHead)
		if i < 0 {
			return -1, 0
		}
		i += from
		j := i + len(esmHead)
		for j < len(src) && src[j] >= '0' && src[j] <= '9' {
			j++
		}
		if bytes.HasPrefix(src[j:], esmBody) {
			return i, j
		}
		from = i + len(esmHead)
	}
}
