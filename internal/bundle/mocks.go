package bundle

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"

	"github.com/evanw/esbuild/pkg/api"
)

// Mock is one vi.mock call lifted out of a test file: the specifier the test
// names and the factory it wrote for it.
type Mock struct {
	Spec string
	// Factory is the factory's source, empty for vi.mock('x') without one.
	Factory string
	// Dir is the directory of the file that wrote the call, which is what the
	// specifier resolves against. It is not the entry's own directory when the
	// entry is the wrapper a project with setup files builds.
	Dir string
}

// vitestMockNamespace is where a vi.mock specifier is answered from.
const vitestMockNamespace = "aetox-vitest-mock"

// vitestProbeNamespace and probeEntry are where ProbeAutomocks' one-line module
// lives while esbuild works out what a module exports.
const (
	vitestProbeNamespace = "aetox-vitest-probe"
	probeEntry           = "aetox-vitest-probe-entry"
)

// ScanMocks finds the vi.mock('spec', factory) calls in a test file.
//
// The calls cannot stay where they are: an ES module evaluates every import
// before its first statement, so a registration that runs during the body is
// always too late for the imports above it. vitest solves this by rewriting the
// module; here the specifier is answered by a different module at build time,
// which is the same outcome one layer earlier.
func ScanMocks(src []byte) []Mock {
	s := string(src)
	var out []Mock
	for i := 0; ; {
		j := strings.Index(s[i:], "vi.mock(")
		if j < 0 {
			return out
		}
		start := i + j + len("vi.mock(")
		spec, factory, end := parseMockArgs(s, start)
		if spec != "" {
			out = append(out, Mock{Spec: spec, Factory: factory})
		}
		if end <= start {
			return out
		}
		i = end
	}
}

// parseMockArgs reads the argument list starting at i (just after the open
// paren) and returns the specifier, the factory source and where the call ends.
func parseMockArgs(s string, i int) (spec, factory string, end int) {
	skipSpace := func(k int) int {
		for k < len(s) && (s[k] == ' ' || s[k] == '\n' || s[k] == '\r' || s[k] == '\t') {
			k++
		}
		return k
	}
	i = skipSpace(i)
	if i >= len(s) || (s[i] != '\'' && s[i] != '"' && s[i] != '`') {
		return "", "", i
	}
	q := s[i]
	i++
	var b strings.Builder
	for i < len(s) && s[i] != q {
		if s[i] == '\\' && i+1 < len(s) {
			b.WriteByte(s[i])
			i++
		}
		b.WriteByte(s[i])
		i++
	}
	if i >= len(s) {
		return "", "", i
	}
	if v, err := strconv.Unquote(string(q) + b.String() + string(q)); err == nil {
		spec = v
	} else {
		spec = b.String()
	}
	i++ // closing quote
	i = skipSpace(i)
	if i >= len(s) || s[i] != ',' {
		for i < len(s) && s[i] != ')' {
			i++
		}
		return spec, "", i + 1
	}
	i++ // comma
	i = skipSpace(i)
	start := i
	depth := 0
	for i < len(s) {
		switch s[i] {
		case '\'', '"', '`':
			q := s[i]
			i++
			for i < len(s) && s[i] != q {
				if s[i] == '\\' {
					i++
				}
				i++
			}
		case '(', '[', '{':
			depth++
		case ')', ']', '}':
			if depth == 0 {
				return spec, strings.TrimSpace(s[start:i]), i + 1
			}
			depth--
		}
		i++
	}
	return spec, strings.TrimSpace(s[start:i]), i
}

// entryImport matches one line of a test entry this package wrote
// (testentry.go): `import "<absolute path>"`, the project's setup files first
// and the test file last.
var entryImport = regexp.MustCompile(`(?m)^import "([^"]+)"$`)

// entryMocks reads the vi.mock calls a test entry stands for.
//
// A project with setup files gets a wrapper entry, and every vi.mock in the
// suite belongs to the test file the wrapper imports rather than to the wrapper
// itself: scanning the entry alone found none of them, so a factory the test
// wrote was never answered. Every file the wrapper names is read; a file that
// does not exist or cannot be read is skipped, because the build reports that
// on its own.
func entryMocks(entrySrc []byte) []Mock {
	var out []Mock
	for _, m := range entryImport.FindAllSubmatch(entrySrc, -1) {
		src, err := os.ReadFile(filepath.FromSlash(string(m[1])))
		if err != nil {
			continue
		}
		found := ScanMocks(src)
		for i := range found {
			found[i].Dir = filepath.Dir(filepath.FromSlash(string(m[1])))
		}
		out = append(out, found...)
	}
	return out
}

// importedNames reads the names an importer takes from one specifier. The
// answer decides which bindings a factory's module must declare: an ES module's
// named exports are fixed at build time, so they are read from the code that
// asks for them rather than guessed.
func importedNames(importer, spec string) []string {
	src, err := os.ReadFile(importer)
	if err != nil {
		return nil
	}
	s := string(src)
	seen := map[string]bool{}
	var names []string
	add := func(n string) {
		n = strings.TrimSpace(n)
		if n == "" || seen[n] {
			return
		}
		seen[n] = true
		names = append(names, n)
	}
	quoted := regexp.QuoteMeta(spec)
	// import <clause> from '<spec>'. The clause is read whole: `import x from`,
	// `import { a, b as c } from` and — the form a single regex per kind kept
	// missing — `import x, { a } from`.
	reImport := regexp.MustCompile(`(?s)\bimport\s+([^;'"]*?)\s*from\s*["']` + quoted + `["']`)
	for _, m := range reImport.FindAllStringSubmatch(s, -1) {
		clause := strings.TrimSpace(m[1])
		open := strings.Index(clause, "{")
		if open >= 0 {
			if close := strings.Index(clause[open:], "}"); close >= 0 {
				for _, part := range strings.Split(clause[open+1:open+close], ",") {
					part = strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(part), "type "))
					if i := strings.Index(part, " as "); i >= 0 {
						part = part[:i]
					}
					add(part)
				}
			}
			// `import x, { … }`: what stands before the brace is the default.
			if before := strings.TrimSpace(strings.TrimSuffix(clause[:open], ",")); before != "" {
				add("default")
			}
			continue
		}
		// `import * as ns from`: a namespace binds no name of the module, and
		// the names it will read are the module's own (ProbeMocks).
		if strings.HasPrefix(clause, "*") {
			continue
		}
		if clause != "" {
			add("default")
		}
	}
	return names
}

// mockProbe is what esbuild says about the module one specifier names: where
// it is once resolved, and what it exports.
type mockProbe struct {
	resolved string
	names    []string
}

// mockProbes is one probe per specifier: the mock's own file is what the
// specifier resolves against, and there is one mock per specifier.
type mockProbes map[string]mockProbe

// ProbeMocks asks esbuild where each mocked specifier resolves and what the
// module there exports. The probe builds the module but nothing runs: a
// generated double imports it once when it is first evaluated, the way vitest
// runs the module its automock replaces.
//
// Two things need this answer. An automock declares the real module's exports,
// and a namespace import (`import * as ns from 'x'`) names none of its own, so
// neither can be read from the importer. And a mock has to be ONE module: the
// file that calls vi.mock and the component that imports the same module are
// usually written with different specifier text (`../lib/stores/workbench.svelte`
// and `./stores/workbench.svelte`), and vitest answers both from the module one
// resolution step found. The resolved path here is that step.
//
// vitest learns the same list statically too — its automock keeps the module's
// body and rewrites its export statements (@vitest/mocker/dist/chunk-automock.js:
// 396-502) — and here esbuild reports the names from the module's own static
// exports, which is the same list one toolchain further out.
//
// A specifier that cannot be resolved or built is left out: the mock then
// declares the names its importer asks for, one module per importer, which is
// what it did before.
func ProbeMocks(mocks []Mock, tmpl api.BuildOptions) mockProbes {
	out := mockProbes{}
	for _, m := range mocks {
		if m.Dir == "" {
			continue
		}
		if _, ok := out[m.Spec]; ok {
			continue
		}
		// A probe with no names is no probe: a module that resolved but declared
		// nothing gives the mock no export list to share, and a shared module
		// that declares nothing fails every import of it. The specifier is then
		// answered per importer, from the names that importer asks for.
		if p, err := probeExports(m.Dir, m.Spec, tmpl); err == nil && len(p.names) > 0 {
			out[m.Spec] = p
		}
	}
	return out
}

// probeExports builds `export * from '<spec>'` as the only entry and reads the
// names esbuild reports for the output chunk. `export *` is the one form that
// asks for every name without also demanding a default the module may not have.
// The module the specifier resolved to is the probe's own input.
func probeExports(dir, spec string, tmpl api.BuildOptions) (mockProbe, error) {
	src := "export * from " + strconv.Quote(spec) + "\n"
	var resolved string
	plugin := api.Plugin{
		Name: "aetox-vitest-probe",
		Setup: func(build api.PluginBuild) {
			build.OnResolve(api.OnResolveOptions{Filter: "^" + regexp.QuoteMeta(probeEntry) + "$"}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				return api.OnResolveResult{Path: probeEntry, Namespace: vitestProbeNamespace}, nil
			})
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: vitestProbeNamespace}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				// The same resolution the build itself will take, asked directly so
				// that the file a mock stands for is the file it names.
				if r := build.Resolve(spec, api.ResolveOptions{ResolveDir: dir, Kind: api.ResolveEntryPoint}); r.Path != "" {
					resolved = r.Path
				}
				return api.OnLoadResult{Contents: &src, Loader: api.LoaderJS, ResolveDir: dir}, nil
			})
		},
	}
	opt := tmpl
	opt.Plugins = append([]api.Plugin{plugin}, tmpl.Plugins...)
	opt.AbsWorkingDir = dir
	opt.EntryPoints = []string{probeEntry}
	opt.Outfile = "probe.mjs"
	opt.Write = false
	opt.Metafile = true
	opt.LogLevel = api.LogLevelSilent
	res := api.Build(opt)
	if len(res.Errors) > 0 {
		return mockProbe{}, fmt.Errorf("%s", formatMessages(res.Errors))
	}
	var mf struct {
		Outputs map[string]struct {
			Exports []string `json:"exports"`
		} `json:"outputs"`
	}
	if err := json.Unmarshal([]byte(res.Metafile), &mf); err != nil {
		return mockProbe{}, err
	}
	seen := map[string]bool{}
	var names []string
	for _, o := range mf.Outputs {
		for _, n := range o.Exports {
			if !seen[n] {
				seen[n] = true
				names = append(names, n)
			}
		}
	}
	sort.Strings(names)
	return mockProbe{resolved: resolved, names: names}, nil
}

// jsReserved is every name a binding cannot be declared with, so an export of
// that name has to be written as an alias (`export { __m0 as class }`).
var jsReserved = map[string]bool{
	"await": true, "break": true, "case": true, "catch": true, "class": true,
	"const": true, "continue": true, "debugger": true, "default": true,
	"delete": true, "do": true, "else": true, "enum": true, "export": true,
	"extends": true, "false": true, "finally": true, "for": true,
	"function": true, "if": true, "import": true, "in": true,
	"instanceof": true, "let": true, "new": true, "null": true, "return": true,
	"static": true, "super": true, "switch": true, "this": true, "throw": true,
	"true": true, "try": true, "typeof": true, "var": true, "void": true,
	"while": true, "with": true, "yield": true,
}

var jsIdent = regexp.MustCompile(`^[A-Za-z_$][\w$]*$`)

// mockLocal is the object a generated module reads its exports from. It is
// unlikely to be a name the real module exports, and a module that did export
// it would otherwise collide with this binding.
const mockLocal = "__aetoxMock"

// writeExports declares one binding per name, reading it from mockLocal.
// `default` is always written as the module's own default export.
func writeExports(js *strings.Builder, names []string, defaultExpr string) {
	for i, n := range names {
		if n == "default" {
			continue
		}
		switch {
		case jsIdent.MatchString(n) && !jsReserved[n]:
			fmt.Fprintf(js, "export const %s = %s[%s]\n", n, mockLocal, strconv.Quote(n))
		case jsIdent.MatchString(n):
			fmt.Fprintf(js, "const __m%d = %s[%s]\nexport { __m%d as %s }\n", i, mockLocal, strconv.Quote(n), i, n)
		default:
			// A module namespace name that is not an identifier
			// (`export { a as "a-b" }`) has no binding to import in the code
			// this answers; it is left out rather than guessed at.
		}
	}
	fmt.Fprintf(js, "export default %s\n", defaultExpr)
}

// mockPlugin answers every specifier a test file mocked with the factory it
// wrote, or — when it wrote none — with a module of spies built from the real
// module's export names (probes, from ProbeMocks).
//
// One mock per module, not per importer: the test that calls vi.mock and the
// component that imports the same file write different specifier text, and
// vitest answers both from the module one resolution step found. So the module
// is keyed by the file it resolved to, and declares the exports esbuild reported
// for it — the only list that is the same for every importer.
//
// When the probe found nothing to say, the mock falls back to one module per
// importer, declaring what that importer asks for: a bundle has no way to know
// what a factory will return before it runs, and an unprobed specifier has no
// export list at all.
func mockPlugin(mocks []Mock, probes mockProbes) api.Plugin {
	bySpec := map[string]Mock{}
	for _, m := range mocks {
		bySpec[m.Spec] = m
	}
	// byPath is what each module being answered stands for, which the resolve
	// step decides and the load step reads.
	byPath := map[string]mockTarget{}
	// What each mock stands for, by the file it resolved to: a module written
	// against the same file with different specifier text is answered here too.
	byResolved := map[string]mockProbe{}
	bySpecPath := map[string]Mock{}
	for _, m := range mocks {
		if p, ok := probes[m.Spec]; ok && p.resolved != "" {
			if _, seen := byResolved[p.resolved]; !seen {
				byResolved[p.resolved] = p
				bySpecPath[p.resolved] = m
			}
		}
	}
	var mu sync.Mutex
	resolved := map[string]string{}
	resolving := map[string]bool{}
	answer := func(t mockTarget) api.OnResolveResult {
		path := t.resolved
		if path == "" {
			// No probe: the importer travels with the spec, because its import
			// clause is the only list of names there is.
			path = t.spec + "\x00" + t.importer
		}
		mu.Lock()
		if _, seen := byPath[path]; !seen {
			byPath[path] = t
		}
		mu.Unlock()
		return api.OnResolveResult{Path: path, Namespace: vitestMockNamespace}
	}
	return api.Plugin{
		Name: "aetox-vitest-mock",
		Setup: func(build api.PluginBuild) {
			if len(bySpec) == 0 {
				return
			}
			build.OnResolve(api.OnResolveOptions{Filter: `.*`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				// An import written inside one of these generated modules — the
				// real module a factory asked for through importOriginal — is
				// esbuild's to resolve, from the importer's own directory
				// (OnLoadResult.ResolveDir). Answering it here would put the
				// double in the place of the thing it doubles.
				if args.Namespace == vitestMockNamespace {
					return api.OnResolveResult{}, nil
				}
				dir := filepath.Dir(args.Importer)
				if m, ok := bySpec[args.Path]; ok {
					t := mockTarget{mock: m, spec: args.Path, importer: args.Importer}
					if p, probed := probes[args.Path]; probed && p.resolved != "" {
						t.resolved, t.names = p.resolved, p.names
					}
					return answer(t), nil
				}
				// Not the text the test wrote: the same file may still be meant. A
				// component imports './stores/workbench.svelte' where its test says
				// '../lib/stores/workbench.svelte', and vitest answers both from one
				// mock because it matches on the resolved id. Only relative
				// specifiers are resolved here — a package name or a configured
				// alias is matched by its text alone, which is the limit this step
				// did not lift.
				if len(byResolved) == 0 || !strings.HasPrefix(args.Path, ".") {
					return api.OnResolveResult{}, nil
				}
				key := dir + "\x00" + args.Path
				mu.Lock()
				abs, cached := resolved[key]
				busy := resolving[key]
				if !cached && !busy {
					resolving[key] = true
				}
				mu.Unlock()
				if busy {
					// Our own resolve of this very import, coming back through this
					// plugin: let esbuild answer it.
					return api.OnResolveResult{}, nil
				}
				if !cached {
					// ResolveEntryPoint is the only kind esbuild accepts here; the
					// answer is the file, which is all this asks for.
					r := build.Resolve(args.Path, api.ResolveOptions{ResolveDir: dir, Kind: api.ResolveEntryPoint})
					abs = r.Path
					mu.Lock()
					resolved[key] = abs
					delete(resolving, key)
					mu.Unlock()
				}
				if _, mocked := byResolved[abs]; !mocked {
					return api.OnResolveResult{}, nil
				}
				p := byResolved[abs]
				return answer(mockTarget{mock: bySpecPath[abs], spec: args.Path, importer: args.Importer, resolved: p.resolved, names: p.names}), nil
			})
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: vitestMockNamespace}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				mu.Lock()
				t := byPath[args.Path]
				mu.Unlock()
				out := mockModuleSource(t)
				// A factory is TypeScript as often as not: a type argument
				// (`importOriginal<typeof import('x')>()`) is a parse error to
				// the JavaScript loader, so the generated module is read as TS.
				// ResolveDir is the directory of the file that WROTE the factory,
				// not of the file this double is standing in for: a factory says
				// `import('./mocks/wailsApp')` from where the test wrote it, and
				// a component that imports the same mocked module lives elsewhere.
				return api.OnLoadResult{Contents: &out, Loader: api.LoaderTS, ResolveDir: t.dir()}, nil
			})
		},
	}
}

// mockTarget is one mocked module being answered: the mock the test wrote, the
// module it stands for when that is known, and the importer to fall back on.
type mockTarget struct {
	mock     Mock
	spec     string
	importer string
	resolved string   // absolute path of the real module, when the probe found it
	names    []string // what that module exports, when the probe found them
}

// dir is where the specifier this target names is resolved from: the directory
// of the file that wrote the mock, which is also where a factory's own imports
// belong.
func (t mockTarget) dir() string {
	if t.mock.Dir != "" {
		return t.mock.Dir
	}
	return filepath.Dir(t.importer)
}

// mockModuleSource is the module one vi.mock call is answered with.
//
// A factory's module is the factory's own object, spread into exports of the
// names its importer asks for. Without a factory it is a namespace of spies: one
// per export of the real module, the same spy for the whole file, which is what
// makes mockClear, mockReturnValue and mock.calls work on it at all. vitest
// reaches that shape by running the module and handing its namespace to
// mockObject (@vitest/mocker/dist/index.js:3-119), and so does this: the real
// module is imported, and __aetoxAutomock turns what it exports into the same
// shape vitest's mockObject would. The names esbuild reports are what lets the
// generated module declare those exports before any of this runs.
func mockModuleSource(t mockTarget) string {
	m := t.mock
	var js strings.Builder
	// What the module declares. When the probe named the real module's exports,
	// that list is the module's: one module answers every importer, so the list
	// cannot depend on which one asked first. Without a probe the module belongs
	// to this importer alone, and its import clause is all there is to go on.
	names := append([]string(nil), t.names...)
	if t.resolved == "" {
		names = append(names, importedNames(t.importer, t.spec)...)
	}
	original := t.resolved
	if original == "" {
		original = t.spec
	}
	if m.Factory == "" {
		names = uniqueSorted(append(names, "default"))
		js.WriteString("import { __aetoxAutomock } from 'vitest'\n")
		// The real module is imported, not copied: vitest's automock keeps the
		// module's body and only rewrites its export statements
		// (@vitest/mocker/dist/chunk-automock.js:457-522), so the module a test
		// mocks this way does run — once, when the double is first imported —
		// and what it exports decides what each spy is. Importing it is the only
		// way to know that before the double answers.
		fmt.Fprintf(&js, "import * as __aetoxOriginal from %s\n", strconv.Quote(original))
		js.WriteString("const " + mockLocal + " = __aetoxAutomock(__aetoxOriginal, " + jsonArray(names) + ")\n")
		writeExports(&js, names, mockLocal+".default")
		return js.String()
	}

	// A factory is user code: it may answer an object or a promise (the common
	// `() => import('./mocks/wailsApp')` answers a promise), and it may ask for
	// the module it replaces. vitest hands it
	// `() => importActual(path, importer)` (chunks/test.DNmyFkvJ.js:3566-3569)
	// and waits for whatever it answers (chunk-registry.js `ManualMockedModule.
	// resolve`). An ES module can await at its top level, so both are the same
	// shape here.
	needsOriginal := strings.Contains(m.Factory, "importOriginal")
	js.WriteString("import { vi } from 'vitest'\n")
	if needsOriginal {
		fmt.Fprintf(&js, "import * as __aetoxOriginal from %s\n", strconv.Quote(original))
	}
	// Always awaited, not only when the factory is written `async`: vitest waits
	// for whatever a factory answers (@vitest/mocker/dist/chunk-registry.js,
	// `ManualMockedModule.resolve`), and a plain factory may still answer a
	// promise — the common `() => import('./mocks/wailsApp')` does.
	js.WriteString("const " + mockLocal + " = await (")
	js.WriteString(m.Factory)
	js.WriteString(")(")
	if needsOriginal {
		js.WriteString("() => Promise.resolve(__aetoxOriginal)")
	}
	js.WriteString(")\n")
	writeExports(&js, uniqueSorted(append(names, "default")), mockLocal)
	return js.String()
}

// jsonArray is names as the argument a generated module calls with.
func jsonArray(names []string) string {
	b, err := json.Marshal(names)
	if err != nil {
		return "[]"
	}
	return string(b)
}

// uniqueSorted is the export list of one mocked module: what its importer asks
// for, what the real module exports, and `default`, each once.
func uniqueSorted(names []string) []string {
	seen := map[string]bool{}
	out := make([]string, 0, len(names))
	for _, n := range names {
		if n == "" || seen[n] {
			continue
		}
		seen[n] = true
		out = append(out, n)
	}
	sort.Strings(out)
	return out
}
