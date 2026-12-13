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
	"os"
	"regexp"
)

// esmHelper matches esbuild's module initializer helper, under whatever name it
// gave it (`__esm`, or `__esm2` when the entry already declared one).
var esmHelper = regexp.MustCompile(
	`(?m)^var (__esm\d*) = \(fn, res, err\) => function __init\(\) \{\n` +
		`  if \(err\) throw err\[0\];\n` +
		`  try \{\n` +
		`    return fn && \(res = \(0, fn\[__getOwnPropNames\(fn\)\[0\]\]\)\(fn = 0\)\), res;\n` +
		`  \} catch \(e\) \{\n` +
		`    throw err = \[e\], e;\n` +
		`  \}\n` +
		`\};$`)

// resetMarker is the one name the patched helper adds: the list of arms on the
// global object the page and the host share with the shim.
const resetMarker = "__aetoxBundleInits"

// helperWithArm is esbuild's helper, keeping `fn` so the initializer can be put
// back.
func helperWithArm(name string) string {
	return "var __aetoxInit = null;\nvar " + name + ` = (fn, res, err) => {
  var first = fn;
  var used = false;
  var init = function __init() {
    if (__aetoxInit && __aetoxInit !== init) used = true;
    if (err) throw err[0];
    var prev = __aetoxInit;
    __aetoxInit = init;
    try {
      return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
    } catch (e) {
      throw err = [e], e;
    } finally {
      __aetoxInit = prev;
    }
  };
  var arm = function () {
    if (used) return false;
    fn = first;
    err = void 0;
    return true;
  };
  arm.module = __getOwnPropNames(fn)[0];
  (globalThis.` + resetMarker + ` || (globalThis.` + resetMarker + ` = [])).push(arm);
  return init;
};`
}

// armResets rewrites one written bundle so its modules can be evaluated again.
// A bundle with no `__esm` helper holds no ES module of its own to re-run, and
// is left byte for byte as esbuild wrote it.
func armResets(path string) error {
	src, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	if !esmHelper.Match(src) {
		return nil
	}
	out := esmHelper.ReplaceAllFunc(src, func(m []byte) []byte {
		return []byte(helperWithArm(string(esmHelper.FindSubmatch(m)[1])))
	})
	// A helper left in esbuild's shape means the output moved under this patch.
	// Silence there would leave `vi.resetModules` resetting nothing, which is the
	// failure this exists to remove, so it is named instead.
	if esmHelper.Match(out) || !bytes.Contains(out, []byte(resetMarker)) {
		return fmt.Errorf("%s: esbuild's module helper was not in the shape this patch knows", path)
	}
	return os.WriteFile(path, out, 0o644)
}
