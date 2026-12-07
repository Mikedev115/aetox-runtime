package bundle

import (
	"os"
	"regexp"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// Mock is one vi.mock call lifted out of a test file: the specifier the test
// names and the factory it wrote for it.
type Mock struct {
	Spec string
	// Factory is the factory's source, empty for vi.mock('x') without one.
	Factory string
}

// vitestMockNamespace is where a vi.mock specifier is answered from.
const vitestMockNamespace = "aetox-vitest-mock"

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

// importedNames reads the names an importer takes from one specifier. The
// answer decides which bindings the mocked module must declare: an ES module's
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
	// import { a, b as c } from '<spec>'
	reNamed := regexp.MustCompile(`import\s*\{([^}]*)\}\s*from\s*["']` + quoted + `["']`)
	for _, m := range reNamed.FindAllStringSubmatch(s, -1) {
		for _, part := range strings.Split(m[1], ",") {
			part = strings.TrimSpace(part)
			if i := strings.Index(part, " as "); i >= 0 {
				part = part[:i]
			}
			add(part)
		}
	}
	// import defaultName from '<spec>'
	reDefault := regexp.MustCompile(`import\s+([A-Za-z_$][\w$]*)\s*(?:,|from)\s*["']` + quoted + `["']`)
	if len(reDefault.FindAllStringSubmatch(s, -1)) > 0 {
		add("default")
	}
	return names
}

// mockPlugin answers every specifier a test file mocked with the factory it
// wrote. The module it produces declares exactly the names its importer asks
// for, because that is the only list an ES module can be given at build time.
func mockPlugin(mocks []Mock) api.Plugin {
	bySpec := map[string]Mock{}
	for _, m := range mocks {
		bySpec[m.Spec] = m
	}
	return api.Plugin{
		Name: "aetox-vitest-mock",
		Setup: func(build api.PluginBuild) {
			if len(bySpec) == 0 {
				return
			}
			build.OnResolve(api.OnResolveOptions{Filter: `.*`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				if _, ok := bySpec[args.Path]; !ok {
					return api.OnResolveResult{}, nil
				}
				// The importer travels with the spec: its import clause is what
				// names the bindings, and it is different for every file.
				return api.OnResolveResult{Path: args.Path + "\x00" + args.Importer, Namespace: vitestMockNamespace}, nil
			})
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: vitestMockNamespace}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				spec, importer, _ := strings.Cut(args.Path, "\x00")
				m := bySpec[spec]
				body := "new Proxy({}, {get: (t, k) => vi.fn()})"
				if m.Factory != "" {
					body = "(" + m.Factory + ")()"
				}
				var js strings.Builder
				js.WriteString("import { vi } from 'vitest'\n")
				js.WriteString("const m = " + body + "\n")
				bindings := importedNames(importer, spec)
				for _, n := range bindings {
					if n == "default" {
						continue
					}
					js.WriteString("export const " + n + " = m." + n + "\n")
				}
				js.WriteString("export default m\n")
				out := js.String()
				return api.OnLoadResult{Contents: &out, Loader: api.LoaderJS}, nil
			})
		},
	}
}
