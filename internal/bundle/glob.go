package bundle

import (
	"fmt"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// import.meta.glob is vite's way of turning a folder into a map of modules. The
// harness uses both shapes: eager with ?raw/?url for icons and licences, and
// lazy for a folder of role notes that must stay one chunk per file.

var (
	// RE2 has no backreferences, so the two quote characters are matched
	// independently; a call whose quotes disagree is simply not a call this
	// build rewrites, and esbuild then reports the untouched expression.
	globCallRe = regexp.MustCompile(`import\.meta\.glob(?:<[^>]*>)?\(\s*['"]([^'"]*)['"]\s*(?:,\s*(\{[^}]*\}))?\s*\)`)
	globEager  = regexp.MustCompile(`\beager\s*:\s*true\b`)
	globQuery  = regexp.MustCompile(`\bquery\s*:\s*['"]([^'"]*)['"]`)
	globImport = regexp.MustCompile(`\bimport\s*:\s*['"]([^'"]*)['"]`)
	jsExts     = map[string]api.Loader{
		".js": api.LoaderJS, ".mjs": api.LoaderJS, ".cjs": api.LoaderJS,
		".jsx": api.LoaderJSX, ".ts": api.LoaderTS, ".mts": api.LoaderTS,
		".cts": api.LoaderTS, ".tsx": api.LoaderTSX,
	}
)

type globPlugin struct {
	// esmDirname gives every module that uses __dirname or __filename the
	// path of the file itself. It is off for an app build and a plain run,
	// where the CommonJS wrapper is what answers the two names, and on for a
	// test entry build, where a test file written for vitest expects them in
	// an ES module that has neither.
	esmDirname bool
}

// plugin rewrites every call in a JS/TS module before esbuild parses it. A file
// without a call is left to esbuild untouched.
func (p globPlugin) plugin() api.Plugin {
	return api.Plugin{
		Name: "import-meta-glob",
		Setup: func(build api.PluginBuild) {
			build.OnLoad(api.OnLoadOptions{Filter: `\.[cm]?[jt]sx?$`}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				// Only a real file in the file namespace. A query namespace hands
				// its path to its own loader, and reading it here would swallow it.
				if args.Namespace != "file" {
					return api.OnLoadResult{}, nil
				}
				loader, ok := jsExts[strings.ToLower(filepath.Ext(args.Path))]
				if !ok {
					return api.OnLoadResult{}, nil
				}
				raw, err := os.ReadFile(args.Path)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				src := string(raw)
				// The dirname header goes in first, so the imports the glob
				// rewrite prepends stay at the very top of the module.
				injected := false
				if p.esmDirname {
					if header := dirnameHeader(src, args.Path); header != "" {
						src = header + src
						injected = true
					}
				}
				code, changed, err := rewriteGlobs(src, args.Path)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				if !changed && !injected {
					return api.OnLoadResult{}, nil
				}
				return api.OnLoadResult{
					Contents:   &code,
					Loader:     loader,
					ResolveDir: filepath.Dir(args.Path),
					WatchFiles: []string{args.Path},
				}, nil
			})
		},
	}
}

// rewriteGlobs replaces every import.meta.glob call with the map it stands for.
func rewriteGlobs(src, file string) (string, bool, error) {
	matches := globCallRe.FindAllStringSubmatchIndex(src, -1)
	if len(matches) == 0 {
		return src, false, nil
	}
	var imports []string
	out := src
	for i := len(matches) - 1; i >= 0; i-- {
		m := matches[i]
		pattern := src[m[2]:m[3]]
		var opts string
		if m[4] >= 0 {
			opts = src[m[4]:m[5]]
		}
		files, err := expandGlob(file, pattern)
		if err != nil {
			return "", false, err
		}
		eager := globEager.MatchString(opts)
		query := ""
		if q := globQuery.FindStringSubmatch(opts); q != nil {
			query = q[1]
		}
		mode := ""
		if im := globImport.FindStringSubmatch(opts); im != nil {
			mode = im[1]
		}

		var entries []string
		for j, f := range files {
			spec := f
			if query != "" {
				spec += query
			}
			ident := fmt.Sprintf("__aetox_glob_%d_%d", m[0], j)
			switch {
			case eager && mode == "default":
				imports = append(imports, "import "+ident+" from "+strconv.Quote(spec)+";")
				entries = append(entries, strconv.Quote(f)+": "+ident)
			case eager && mode == "*":
				imports = append(imports, "import * as "+ident+" from "+strconv.Quote(spec)+";")
				entries = append(entries, strconv.Quote(f)+": "+ident)
			case eager:
				imports = append(imports, "import "+ident+" from "+strconv.Quote(spec)+";")
				entries = append(entries, strconv.Quote(f)+": "+ident)
			case mode == "default":
				entries = append(entries, strconv.Quote(f)+": () => import("+strconv.Quote(spec)+").then((m) => m.default)")
			default:
				entries = append(entries, strconv.Quote(f)+": () => import("+strconv.Quote(spec)+")")
			}
		}
		repl := "{" + strings.Join(entries, ", ") + "}"
		out = out[:m[0]] + repl + out[m[1]:]
	}
	if len(imports) > 0 {
		out = strings.Join(imports, "\n") + "\n" + out
	}
	return out, true, nil
}

// expandGlob returns the files a pattern names, keyed the way the pattern was
// written ("./dir/x.md"), which is what vite hands back as the map's keys.
func expandGlob(importer, pattern string) ([]string, error) {
	dir, name := path.Split(pattern)
	dir = strings.TrimSuffix(dir, "/")
	if dir == "" {
		dir = "."
	}
	base := filepath.Dir(importer)
	if strings.HasPrefix(dir, "/") {
		return nil, fmt.Errorf("%s: import.meta.glob(%q): only relative patterns are supported", importer, pattern)
	}
	root := filepath.Join(base, filepath.FromSlash(dir))
	re, err := globRegexp(name)
	if err != nil {
		return nil, err
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		return nil, fmt.Errorf("%s: import.meta.glob(%q): %w", importer, pattern, err)
	}
	var files []string
	for _, e := range entries {
		if e.IsDir() || !re.MatchString(e.Name()) {
			continue
		}
		// The key is spelled the way the pattern was, ./ and all: that is what
		// the importing code looks the module up by.
		key := e.Name()
		if dir == "." {
			key = "./" + key
		} else {
			key = dir + "/" + key
		}
		files = append(files, key)
	}
	sort.Strings(files)
	if len(files) == 0 {
		// vite is silent here; a test that expects rows would pass on an empty
		// map, so the build says it instead.
		return nil, fmt.Errorf("%s: import.meta.glob(%q) matched no file", importer, pattern)
	}
	return files, nil
}

// globRegexp turns one path segment pattern into a regexp: * is any run inside
// a name, ? is one character, and everything else is literal.
func globRegexp(pat string) (*regexp.Regexp, error) {
	var b strings.Builder
	b.WriteString("^")
	for _, r := range pat {
		switch r {
		case '*':
			b.WriteString(`[^/]*`)
		case '?':
			b.WriteString(`[^/]`)
		default:
			b.WriteString(regexp.QuoteMeta(string(r)))
		}
	}
	b.WriteString("$")
	return regexp.Compile(b.String())
}
