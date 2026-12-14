package bundle

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// Live bindings: a test that spies on a module namespace expects the module's
// own importers to follow the spy.
//
//   import { openGitTab } from '../lib/stores/workbench.svelte'
//   import * as workbenchStore from '../lib/stores/workbench.svelte'
//   const spy = vi.spyOn(workbenchStore, 'openGitTab')
//   fireEvent.click(review)          // the component calls its own openGitTab
//   expect(spy).toHaveBeenCalled()   // vitest: passes, ours: []
//
// vite reifies a named import as a namespace read at each use
// (`__vite_ssr_import_0__.openGitTab(...)`), so replacing the namespace property
// replaces what the importer calls. An esbuild bundle binds the function once,
// at the import, and no property write can reach that binding.
//
// So the module's exported functions are emitted as wrappers that read a cell at
// call time, and spyOn writes the spy into the same cell (rust/src/js/vitest.js
// spyOn). Only a module a test in the same bundle spies on through a namespace
// is rewritten, and only the names it names: every other module and every other
// export is left exactly as it was.
//
// The cell hangs off the wrapper function itself (`wrapper.__aetoxCell`), so the
// shim needs no module identity: whatever `vi.spyOn(ns, 'x')` receives as the
// property's value carries its own cell.

// liveSpy is one name a test file redefines on a module namespace.
type liveSpy struct {
	// Spec is the specifier the test wrote for the namespace import.
	Spec string
	// Names are the exports the same file hands to vi.spyOn, in source order.
	Names []string
}

// namespaceImport is one `import * as ns from 'spec'` of a test file. The alias
// is everything the same file's `vi.spyOn(alias, 'name')` calls are read by.
var namespaceImport = regexp.MustCompile(`(?m)^\s*import\s+\*\s+as\s+([A-Za-z_$][A-Za-z0-9_$]*)\s+from\s+(?:'([^']+)'|"([^"]+)")`)

// ScanLiveSpies finds the exports a test file spies on through a module
// namespace.
//
// Only the two calls a test can make are read: a namespace import bound to an
// alias, and `vi.spyOn(alias, 'name')` on that alias. A spy taken on a plain
// module object (`vi.spyOn(store, 'x')`, no namespace import) is not this class:
// that object is the same object the code under test reads, so it already
// follows.
func ScanLiveSpies(src []byte) []liveSpy {
	s := string(src)
	bySpec := map[string]*liveSpy{}
	var order []string
	aliasOf := map[string]string{}
	for _, m := range namespaceImport.FindAllStringSubmatch(s, -1) {
		spec := m[2]
		if spec == "" {
			spec = m[3]
		}
		aliasOf[m[1]] = spec
	}
	if len(aliasOf) == 0 {
		return nil
	}
	for alias, spec := range aliasOf {
		for _, name := range spyOnNames(s, alias) {
			t := bySpec[spec]
			if t == nil {
				t = &liveSpy{Spec: spec}
				bySpec[spec] = t
				order = append(order, spec)
			}
			t.Names = appendUnique(t.Names, name)
		}
	}
	out := make([]liveSpy, 0, len(order))
	for _, spec := range order {
		if t := bySpec[spec]; t != nil && len(t.Names) > 0 {
			out = append(out, *t)
		}
	}
	return out
}

// spyOnNames is every name `vi.spyOn(alias, 'name')` names in src.
func spyOnNames(s, alias string) []string {
	var out []string
	needle := "vi.spyOn(" + alias
	for i := 0; ; {
		j := strings.Index(s[i:], needle)
		if j < 0 {
			return out
		}
		at := i + j + len(needle)
		// The alias has to be the whole first argument: `vi.spyOn(aliasX, …)` is
		// another object.
		k := at
		for k < len(s) && isSpaceByte(s[k]) {
			k++
		}
		if k >= len(s) || s[k] != ',' {
			i = at
			continue
		}
		arg, end := parseParen(s, k+1)
		if name := firstStringLiteral(arg); name != "" {
			out = append(out, name)
		}
		if end <= at {
			return out
		}
		i = end
	}
}

// firstStringLiteral is the value of a quoted literal, or "" when arg does not
// start with one. The accessor form (`vi.spyOn(ns, 'x', 'get')`) still starts
// with the name.
func firstStringLiteral(arg string) string {
	arg = strings.TrimSpace(arg)
	if len(arg) < 2 {
		return ""
	}
	q := arg[0]
	if q != '\'' && q != '"' && q != '`' {
		return ""
	}
	for i := 1; i < len(arg); i++ {
		if arg[i] == '\\' {
			i++
			continue
		}
		if arg[i] == q {
			return arg[1:i]
		}
	}
	return ""
}

func appendUnique(list []string, s string) []string {
	for _, v := range list {
		if v == s {
			return list
		}
	}
	return append(list, s)
}

// liveTargets reads each test file and returns the modules it spies on through
// a namespace, keyed by absolute path. A specifier that cannot be placed on disk
// is dropped: nothing can be wrapped without a file to wrap.
func liveTargets(files map[string]bool) map[string][]string {
	out := map[string][]string{}
	seen := map[string]bool{}
	for file := range files {
		if seen[strings.ToLower(file)] {
			continue
		}
		seen[strings.ToLower(file)] = true
		src, err := os.ReadFile(file)
		if err != nil {
			continue
		}
		for _, spy := range ScanLiveSpies(src) {
			path := resolveLiveSpec(filepath.Dir(file), spy.Spec)
			if path == "" {
				continue
			}
			out[path] = appendUniqueSorted(out[path], spy.Names...)
		}
	}
	return out
}

func appendUniqueSorted(list []string, names ...string) []string {
	for _, n := range names {
		list = appendUnique(list, n)
	}
	return list
}

// liveExtensions is what a specifier without one may stand for. `.svelte.ts` is
// first because the app's rune stores are named `<name>.svelte.ts` and imported
// as `<name>.svelte` — the one shape a plain extension walk misses.
var liveExtensions = []string{".svelte.ts", ".svelte.js", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"}

// resolveLiveSpec places a specifier on disk the way esbuild would for the
// shapes the app uses: a relative path, with or without the extension its file
// actually carries.
func resolveLiveSpec(dir, spec string) string {
	if !strings.HasPrefix(spec, "./") && !strings.HasPrefix(spec, "../") {
		return ""
	}
	base := filepath.Clean(filepath.Join(dir, filepath.FromSlash(spec)))
	if st, err := os.Stat(base); err == nil && !st.IsDir() {
		return base
	}
	for _, ext := range liveExtensions {
		if st, err := os.Stat(base + ext); err == nil && !st.IsDir() {
			return base + ext
		}
	}
	for _, ext := range liveExtensions {
		p := filepath.Join(base, "index"+ext)
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			return p
		}
	}
	return ""
}

// liveDecl matches a top-level exported function declaration: the only shape
// this rewrite understands, and the shape every store the tests spy on uses.
func liveDecl(name string) *regexp.Regexp {
	return regexp.MustCompile(`(?m)^export\s+(async\s+)?function\s+` + regexp.QuoteMeta(name) + `\s*\(`)
}

// liveHelper is the per-module helper the wrappers call. It is a function
// declaration so a call made during the module's own init finds it, and it
// keeps the cell on the wrapper itself: the shim's spyOn reads
// `value.__aetoxCell` without knowing which module the value came from.
const liveHelper = `function __aetoxLiveCell(fn, impl) {
  return fn.__aetoxCell || (fn.__aetoxCell = { impl: impl, current: impl })
}
function __aetoxLive(fn, impl, self, args) {
  return __aetoxLiveCell(fn, impl).current.apply(self, args)
}
`

// WrapLiveExports rewrites the exported functions names in src so that a spy on
// the module namespace is what their importers call.
//
// Each declaration keeps its body and its name is given to a local
// implementation: `export function f(a) {…}` becomes `function __aetoxLive1(a)
// {…}` plus, at the end of the module, `export function f(...args) { return
// __aetoxLive(f, __aetoxLive1, this, args) }`. Both are function declarations,
// so hoisting is unchanged and a call the module makes to its own `f` — before
// or after the declaration — reaches the wrapper, which is what a live binding
// does under vite as well.
func WrapLiveExports(src []byte, names []string) ([]byte, bool) {
	if len(names) == 0 {
		return src, false
	}
	s := string(src)
	var tail strings.Builder
	wrapped := 0
	for _, name := range names {
		re := liveDecl(name)
		loc := re.FindStringSubmatchIndex(s)
		if loc == nil {
			continue
		}
		// An overload signature (`export function f(a: string): void;`) has no body
		// and must be left alone: renaming half of a TS overload pair is a build
		// error, and the pair is not a shape any store here uses.
		open := strings.IndexByte(s[loc[1]:], '{')
		semi := strings.IndexByte(s[loc[1]:], ';')
		if open < 0 || (semi >= 0 && semi < open) {
			continue
		}
		impl := "__aetoxLiveImpl" + itoa(wrapped+1)
		// Drop the export keyword and give the declaration the impl's name. The
		// match ends just past the opening paren, which stays where it was.
		repl := "function " + impl + " ("
		if loc[2] >= 0 {
			repl = s[loc[2]:loc[3]] + repl
		}
		s = s[:loc[0]] + repl + s[loc[1]:]
		tail.WriteString("export function " + name + "(...args) { return __aetoxLive(" + name + ", " + impl + ", this, args) }\n")
		// The cell has to exist before a spy is taken, not on the first call: a
		// test that spies before the component ever calls the function would
		// otherwise find nothing to point at.
		tail.WriteString("__aetoxLiveCell(" + name + ", " + impl + ");\n")
		wrapped++
	}
	if wrapped == 0 {
		return src, false
	}
	out := liveHelper + s
	if !strings.HasSuffix(out, "\n") {
		out += "\n"
	}
	out += tail.String()
	return []byte(out), true
}

// itoa is strconv.Itoa for the one place a small number becomes a name.
func itoa(n int) string {
	if n == 0 {
		return "0"
	}
	var b [8]byte
	i := len(b)
	for n > 0 {
		i--
		b[i] = byte('0' + n%10)
		n /= 10
	}
	return string(b[i:])
}

// livePlugin rewrites the modules a test spies on through a namespace. The set
// is read before the build (liveTargets), so a module loaded for one entry is
// wrapped for every entry's spies rather than for whichever test happened to be
// parsed first.
func livePlugin(targets map[string][]string) api.Plugin {
	byLower := make(map[string][]string, len(targets))
	for path, names := range targets {
		byLower[strings.ToLower(filepath.Clean(path))] = names
	}
	return api.Plugin{
		Name: "aetox-vitest-live-bindings",
		Setup: func(build api.PluginBuild) {
			build.OnLoad(api.OnLoadOptions{Filter: `\.[cm]?[jt]s$`}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				// A rune module is compiled by the svelte plugin, which owns `$state`:
				// answering its load here would hand esbuild raw runes. That plugin
				// wraps this module after compiling it instead (plugin.go).
				if isRuneModule(filepath.Base(args.Path)) {
					return api.OnLoadResult{}, nil
				}
				names := byLower[strings.ToLower(filepath.Clean(args.Path))]
				if len(names) == 0 {
					return api.OnLoadResult{}, nil
				}
				src, err := os.ReadFile(args.Path)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				out, changed := WrapLiveExports(src, names)
				if !changed {
					return api.OnLoadResult{}, nil
				}
				loader := api.LoaderTS
				switch strings.ToLower(filepath.Ext(args.Path)) {
				case ".js", ".mjs", ".cjs":
					loader = api.LoaderJS
				}
				text := string(out)
				return api.OnLoadResult{Contents: &text, Loader: loader, ResolveDir: filepath.Dir(args.Path)}, nil
			})
		},
	}
}
