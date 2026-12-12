package bundle

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// ResolveRule is one specifier a test build answers with another file. A test
// that imports the Wails bindings, or Monaco, needs the project's doubles for
// them — under vitest a vite plugin does this, and a test bundle built here
// needs the same map or it loads the native-bridge code that cannot exist in a
// page.
type ResolveRule struct {
	// Pattern is a regular expression matched against the whole specifier, the
	// way esbuild's OnResolve filter is: "wailsjs/go/main/App$" matches an
	// import that ends there, whatever relative path led to it.
	Pattern string `json:"pattern"`
	// To is the file that answers it, relative to the project root.
	To string `json:"to"`
}

// Config is the project's own aetox.config.json. Only the test section exists
// so far, because that is the one a build has needed.
type Config struct {
	Test struct {
		Resolve []ResolveRule `json:"resolve"`
		// Globals puts the shim's describe/it/expect/beforeEach/afterEach on
		// globalThis, which is what vitest's `globals: true` buys a project:
		// @testing-library/svelte registers its afterEach cleanup only when a
		// global afterEach exists when it is imported, and without it the
		// previous test's DOM is still in the document for the next one.
		Globals bool `json:"globals"`
		// SetupFiles are project files evaluated before every test file, in
		// this order, in that test's own realm — vite's setupFiles.
		SetupFiles []string `json:"setupFiles"`
		// Environment is vite's test.environment: the environment every test
		// file runs in unless the file's own @vitest-environment docblock says
		// otherwise. Empty means the project did not say, and the caller falls
		// back to vite.config and then to the file's imports.
		Environment string `json:"environment"`
	} `json:"test"`
}

// ReadConfig loads aetox.config.json from the project root. A project without
// one is not an error: the file carries overrides, not requirements.
func ReadConfig(root string) (Config, error) {
	var c Config
	p := filepath.Join(root, "aetox.config.json")
	b, err := os.ReadFile(p)
	if err != nil {
		if os.IsNotExist(err) {
			return c, nil
		}
		return c, err
	}
	if err := json.Unmarshal(b, &c); err != nil {
		return c, fmt.Errorf("%s: %w", p, err)
	}
	return c, nil
}

// resolveKey is what the one OnResolve filter matches. Every rule names a
// package or a path segment, so the filter only has to catch the imports that
// could match any rule; the rules themselves decide.
const resolveKey = `wailsjs|monaco`

// resolvePlugin answers the configured specifiers before anything else looks at
// them. It runs first in the plugin list on purpose: a relative import such as
// "../../wailsjs/go/main/App" is the shape these rules exist for, and the
// loader that reads the disk would otherwise win — which is exactly how the
// real Wails bindings ended up inside a test bundle once.
func resolvePlugin(root string, rules []ResolveRule) api.Plugin {
	type compiled struct {
		rule ResolveRule
		re   *regexp.Regexp
	}
	var all []compiled
	for _, r := range rules {
		re, err := regexp.Compile(r.Pattern)
		if err != nil {
			continue // a rule that cannot match is reported by nothing else; see the config test
		}
		all = append(all, compiled{rule: r, re: re})
	}
	return api.Plugin{
		Name: "aetox-resolve",
		Setup: func(build api.PluginBuild) {
			build.OnResolve(api.OnResolveOptions{Filter: resolveKey}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				for _, c := range all {
					if !c.re.MatchString(args.Path) {
						continue
					}
					to := c.rule.To
					if !filepath.IsAbs(to) {
						to = filepath.Join(root, filepath.FromSlash(to))
					}
					if _, err := os.Stat(to); err != nil {
						return api.OnResolveResult{}, fmt.Errorf("aetox.config.json: %q -> %s: %w", c.rule.Pattern, c.rule.To, err)
					}
					if os.Getenv("AETOX_BUNDLE_DEBUG") != "" {
						fmt.Fprintf(os.Stderr, "resolve: %s -> %s\n", args.Path, c.rule.To)
					}
					return api.OnResolveResult{Path: to, Namespace: mockNamespace}, nil
				}
				if os.Getenv("AETOX_BUNDLE_DEBUG") != "" && strings.Contains(args.Path, "wailsjs") {
					fmt.Fprintf(os.Stderr, "resolve: %s -> no rule\n", args.Path)
				}
				return api.OnResolveResult{}, nil
			})

			// A double answers as CommonJS on purpose: esbuild checks an ES module's
			// named exports against the import clause and fails the build for a name
			// the double does not carry, while a CommonJS module's names are looked up
			// at run time — which is what vitest gives the test, an undefined binding.
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: mockNamespace}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				js := "module.exports = require(" + strconv.Quote(filepath.ToSlash(args.Path)) + ")\n"
				return api.OnLoadResult{
					Contents:   &js,
					Loader:     api.LoaderJS,
					ResolveDir: filepath.Dir(args.Path),
				}, nil
			})
		},
	}
}

// mockNamespace is where a configured double is loaded: the file itself keeps
// its own module system, and this layer only changes how its names are read.
const mockNamespace = "aetox-mock"
