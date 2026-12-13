package bundle

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

// A test file is written for vitest, which runs it as an ES module on a runtime
// that supplies __dirname and __filename. The bundle a test entry build makes
// had neither, so these tests hold the two halves of that: what the header
// says for one file, and that a real esbuild pass over two modules comes out
// with each module's own path and no redeclaration.

func TestDirnameHeaderOneFile(t *testing.T) {
	root := filepath.ToSlash(t.TempDir())
	at := func(parts ...string) string { return filepath.Join(append([]string{root}, parts...)...) }

	cases := []struct {
		name string
		src  string
		file string
		// want holds the lines the header must carry, in order; anything else
		// it declares fails the case.
		want []string
	}{
		{
			name: "both names, path of this file",
			src:  "const here = __dirname\nexport const self = __filename\n",
			file: at("src", "a.test.ts"),
			want: []string{
				"var __dirname = " + strconv.Quote(root+"/src"),
				"var __filename = " + strconv.Quote(root+"/src/a.test.ts"),
			},
		},
		{
			name: "only __dirname",
			src:  "import path from 'node:path'\nexport const here = __dirname\n",
			file: at("src", "b.test.ts"),
			want: []string{"var __dirname = " + strconv.Quote(root+"/src")},
		},
		{
			name: "only __filename",
			src:  "export const self = __filename\n",
			file: at("c.test.mts"),
			want: []string{"var __filename = " + strconv.Quote(root+"/c.test.mts")},
		},
		{
			name: "declares __dirname itself keeps it, __filename still injected",
			src:  "const __dirname = path.dirname(fileURLToPath(import.meta.url))\nexport const here = __dirname + __filename\n",
			file: at("src", "own.test.ts"),
			want: []string{"var __filename = " + strconv.Quote(root+"/src/own.test.ts")},
		},
		{
			name: "declares both itself gets nothing",
			src:  "function __dirname() { return 1 }\nclass __filename {}\nexport const x = [__dirname, __filename]\n",
			file: at("src", "both.test.js"),
			want: nil,
		},
		{
			name: "a var declaration is a declaration too",
			src:  "var __dirname = 'mine'\nexport const here = __dirname\n",
			file: at("var.test.ts"),
			want: nil,
		},
		{
			name: "a use is not a declaration",
			src:  "export const here = __dirname\nexport const there = __filename\n",
			file: at("use.test.tsx"),
			want: []string{
				"var __dirname = " + strconv.Quote(root),
				"var __filename = " + strconv.Quote(root+"/use.test.tsx"),
			},
		},
		{
			name: "silent when the file mentions neither",
			src:  "export const answer = 42\n",
			file: at("plain.test.ts"),
			want: nil,
		},
		{
			name: "node_modules is left exactly as it ships",
			src:  "export const here = __dirname\n",
			file: at("node_modules", "dep", "index.js"),
			want: nil,
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			header := dirnameHeader(c.src, c.file)
			lines := strings.Split(strings.TrimSuffix(header, "\n"), "\n")
			if header == "" {
				lines = nil
			}
			if len(lines) != len(c.want) {
				t.Fatalf("header has %d line(s), want %d:\n%s", len(lines), len(c.want), header)
			}
			for i, want := range c.want {
				if !strings.HasPrefix(lines[i], want) {
					t.Errorf("line %d is %q, want it to start with %q", i+1, lines[i], want)
				}
			}
		})
	}
}

// A root that a JS string literal cannot hold raw — a backslash, a quote, Thai
// text, a line separator — must not end the string early: the header is read by
// V8 in the page, and a broken literal there fails the whole file with a
// syntax error that names no path.
func TestDirnameHeaderQuotesThePath(t *testing.T) {
	root := filepath.ToSlash(t.TempDir())
	file := filepath.Join(root, "โปรเจกต์ ของ ฉัน", "a\"b\\c.ts")
	header := dirnameHeader("export const here = __dirname\n", file)
	if header == "" {
		t.Fatal("no header for a path that needs quoting")
	}
	want := filepath.ToSlash(filepath.Dir(filepath.ToSlash(file)))
	got := quotedValue(t, header)
	if got != want {
		t.Errorf("value is %q, want %q", got, want)
	}
	if strings.Count(header, "\n") != 1 {
		t.Errorf("the header broke the path across lines:\n%s", header)
	}
}

// quotedValue reads the string literal off the header's first line,
// the way a JS parser would: a JSON decode of the literal is the same escape
// rules for everything a path can hold.
func quotedValue(t *testing.T, header string) string {
	t.Helper()
	line := strings.SplitN(header, "\n", 2)[0]
	i := strings.Index(line, "= ")
	if i < 0 {
		t.Fatalf("no assignment in %q", line)
	}
	var s string
	if err := json.Unmarshal([]byte(line[i+2:len(line)-1]), &s); err != nil {
		t.Fatalf("%q is not a whole string literal: %v", line, err)
	}
	return s
}

// TestDirnameHeaderInRealBuild is the wiring: two modules, each with its own
// path, over a real esbuild pass with the plugin a test entry build installs.
// Without the injection in BuildEntry neither path is in the output; with the
// wrong one both modules read the same. A module that declares __dirname itself
// must still compile — an injected declaration beside it is a redeclaration,
// which esbuild reports as a syntax error and nothing else.
func TestDirnameHeaderInRealBuild(t *testing.T) {
	dir := t.TempDir()
	slash := filepath.ToSlash(dir)
	write := func(name, body string) {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write("a.ts", "export const a = __dirname\nexport const af = __filename\n")
	write("nested/b.ts", "export const b = __dirname\n")
	write("own/c.ts", "const __dirname = 'mine'\nexport const c = __dirname\n")
	write("entry.ts", `import { a, af } from './a'
import { b } from './nested/b'
import { c } from './own/c'
export const all = [a, af, b, c]
`)

	// The build a suite really makes: BuildEntry is the call shape
	// internal/tests/tests.go uses for a file that keeps its own build, and it
	// is where the flag has to be set for any of this to reach a test file.
	bundled, err := BuildEntry(Options{
		Root:  dir,
		Store: dir,
		Cache: NewSvelteCache(dir, dir, ""),
	}, filepath.Join(dir, "entry.ts"), filepath.Join(dir, "out", "bundle.mjs"))
	if err != nil {
		t.Fatalf("build: %v", err)
	}
	raw, err := os.ReadFile(bundled)
	if err != nil {
		t.Fatalf("build: %v", err)
	}
	out := string(raw)

	for _, want := range []string{slash, slash + "/nested", slash + "/a.ts", "mine"} {
		if !strings.Contains(out, want) {
			t.Errorf("the bundle does not hold %q: a module did not get its own path", want)
		}
	}
	if strings.Contains(out, slash+"/own") {
		t.Errorf("the module that declares __dirname got a second declaration: %s", slash+"/own")
	}
}

// TestDirnameInBatchBuild is the other call site, and the one most files take:
// `aetox-rt test` builds every file without a vi.mock in one pass,
// BuildEntries, and a batch that carried no dirname would leave a whole run
// without it while the single-file build had it.
func TestDirnameInBatchBuild(t *testing.T) {
	dir := t.TempDir()
	write := func(name, body string) string {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
		return p
	}
	// A call, not an exported const: the batch wrapper imports each entry for
	// its side effects alone, and esbuild drops an export nothing reads.
	one := write("one.test.ts", "console.log(__dirname, __filename)\n")
	deep := write("two/deep.test.ts", "console.log(__dirname)\n")

	built, err := BuildEntries(Options{
		Root:  dir,
		Store: dir,
		Cache: NewSvelteCache(dir, dir, ""),
	}, []string{one, deep}, filepath.Join(dir, "out-batch"))
	if err != nil {
		t.Fatalf("batch build: %v", err)
	}
	if len(built) != 2 {
		t.Fatalf("the batch build returned %d bundle(s), want 2", len(built))
	}
	// The map is keyed by the wrapper the batch wrote, so which bundle is which
	// has to be read off the paths in it: one holds the directory of two files
	// and the other holds the nested one, and neither holds the other's.
	slash := filepath.ToSlash(dir)
	flat, nested := 0, 0
	for _, bundle := range built {
		raw, err := os.ReadFile(bundle)
		if err != nil {
			t.Fatalf("%s: %v", bundle, err)
		}
		out := string(raw)
		switch {
		case strings.Contains(out, slash+"/two"):
			nested++
			if strings.Contains(out, `"`+slash+`"`) {
				t.Errorf("%s holds the project root as a dirname as well: the nested file got the wrong one", filepath.Base(bundle))
			}
		case strings.Contains(out, slash):
			flat++
		}
	}
	if flat != 1 || nested != 1 {
		t.Errorf("flat bundles: %d, nested bundles: %d, want 1 and 1", flat, nested)
	}
}
