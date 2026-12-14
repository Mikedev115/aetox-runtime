package bundle

// The second instance a test gets after `vi.resetModules()`.
//
// Under vitest, `vi.resetModules()` marks every project module unevaluated, and
// the next `import()` of one runs its top level again and answers a NEW
// namespace — while every module that already imported the old one keeps it
// (vitest 4.1.12 chunks/utils.BX5Fg8C4.js:29-43). A bundle has one instance per
// module, so neither of the two shapes reset.go can reach is that: leaving the
// module alone answers the old namespace, and re-running it in place replaces
// the object the mounted components hold (reset.go's `used`).
//
// So a test file that calls `resetModules` gets a second bundle beside its own:
// the epoch bundle. Its entry is every module the file reaches with a dynamic
// `import('…')`, each re-exported under an index, built with the file's own
// mocks. The test file's `import('x')` is rewritten to
// `__aetoxEpochImport(file, i, () => import('x'))` (vitest.js): before the first
// reset it is the bundle's own import, the module the static imports already
// hold — vitest answers the same instance there too. After a reset it is the
// host's `import()` of the epoch bundle, and the host's module table is the one
// `vi.resetModules()` empties (rust/src/module.rs reset_project_modules): each
// reset is a fresh evaluation, and two imports between the same two resets share
// one, because they are one file in the host's table.
//
// All the targets of a file are in one bundle on purpose: machineLoadWatch
// imports a component, the store it reads and @testing-library/svelte after one
// reset, and they have to share a Svelte runtime and that store, as they do
// under vitest.

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// epochMarker is what a test file must say before its imports are rewritten.
var epochMarker = []byte("resetModules")

// epochFile is where the epoch bundle of testFile is written. The test file's
// rewrite and the epoch build both name it from the same inputs, so neither has
// to hand the other a path. dev is in the name because a dev and a production
// compile of one file are two bundles (plugin.go NewTestSvelteCache).
func epochFile(root, testFile string, dev bool) string {
	abs, err := filepath.Abs(testFile)
	if err != nil {
		abs = testFile
	}
	key := strings.ToLower(filepath.ToSlash(abs))
	if dev {
		key += "#dev"
	}
	sum := sha256.Sum256([]byte(key))
	return filepath.Join(root, ".aetox-rt", "tmp", "epoch", "epoch-"+hex.EncodeToString(sum[:8])+".mjs")
}

// RewriteEpochImports rewrites the string-literal `import('…')` calls of a test
// file that calls resetModules, and answers the specifiers in index order. A
// file that never resets is returned as it is: its imports answer the bundle's
// own instance, which is what vitest answers without a reset.
//
// A line that starts as a comment is skipped; anything else that reads
// `import(` followed by a quoted string and `)` is a dynamic import.
func RewriteEpochImports(src []byte, file string) ([]byte, []string, bool) {
	if !bytes.Contains(src, epochMarker) {
		return src, nil, false
	}
	var out bytes.Buffer
	var specs []string
	index := map[string]int{}
	quoted := strconv.Quote(filepath.ToSlash(file))
	i := 0
	for {
		k := bytes.Index(src[i:], []byte("import("))
		if k < 0 {
			break
		}
		at := i + k
		if at > 0 && (isIdentByte(src[at-1]) || src[at-1] == '.') || inLineComment(src, at) || afterTypeof(src, at) {
			out.Write(src[i : at+len("import(")])
			i = at + len("import(")
			continue
		}
		j := at + len("import(")
		for j < len(src) && isSpaceByte(src[j]) {
			j++
		}
		if j >= len(src) || (src[j] != '\'' && src[j] != '"') {
			out.Write(src[i:j])
			i = j
			continue
		}
		q := src[j]
		e := bytes.IndexByte(src[j+1:], q)
		if e < 0 || bytes.IndexByte(src[j+1:j+1+e], '\n') >= 0 {
			out.Write(src[i : j+1])
			i = j + 1
			continue
		}
		spec := string(src[j+1 : j+1+e])
		c := j + 1 + e + 1
		for c < len(src) && isSpaceByte(src[c]) {
			c++
		}
		if c >= len(src) || src[c] != ')' {
			out.Write(src[i:c])
			i = c
			continue
		}
		n, seen := index[spec]
		if !seen {
			n = len(specs)
			index[spec] = n
			specs = append(specs, spec)
		}
		out.Write(src[i:at])
		fmt.Fprintf(&out, "globalThis.__aetoxEpochImport(%s, %d, () => import(%s))", quoted, n, strconv.Quote(spec))
		i = c + 1
	}
	if len(specs) == 0 {
		return src, nil, false
	}
	out.Write(src[i:])
	return out.Bytes(), specs, true
}

// afterTypeof reports a type position, `typeof import('x').Name`: TypeScript
// erases it, and a call there would not parse.
func afterTypeof(src []byte, at int) bool {
	return bytes.HasSuffix(bytes.TrimRight(src[:at], " \t"), []byte("typeof"))
}

// inLineComment reports whether the line holding at begins with `//` or `*`.
func inLineComment(src []byte, at int) bool {
	ls := bytes.LastIndexByte(src[:at], '\n') + 1
	line := bytes.TrimLeft(src[ls:at], " \t")
	return bytes.HasPrefix(line, []byte("//")) || bytes.HasPrefix(line, []byte("*"))
}

// epochEntrySource is the epoch bundle's entry: each target re-exported as a
// namespace under its index.
func epochEntrySource(specs []string) string {
	var b strings.Builder
	for i, s := range specs {
		fmt.Fprintf(&b, "export * as t%d from %s\n", i, strconv.Quote(s))
	}
	return b.String()
}

// buildEpochs writes the epoch bundle of every test file in files that needs
// one. tmpl is the test build's own options, so a target resolves, compiles and
// is mocked exactly as it is in the test file's bundle; only the entry, the
// output and the plugins that read the entry change.
func buildEpochs(root string, files map[string]bool, dev bool, tmpl api.BuildOptions, plugins func(testFile string, src []byte) []api.Plugin) error {
	for f := range files {
		if strings.HasPrefix(filepath.Base(f), "entry-") {
			continue
		}
		src, err := os.ReadFile(f)
		if err != nil {
			continue
		}
		_, specs, ok := RewriteEpochImports(src, epochFile(root, f, dev))
		if !ok {
			continue
		}
		if err := buildEpoch(root, f, src, specs, dev, tmpl, plugins(f, src)); err != nil {
			return fmt.Errorf("epoch bundle for %s: %w", f, err)
		}
	}
	return nil
}

func buildEpoch(root, testFile string, src []byte, specs []string, dev bool, tmpl api.BuildOptions, plugins []api.Plugin) error {
	out := epochFile(root, testFile, dev)
	bo := tmpl
	bo.EntryPoints = nil
	bo.Outdir = ""
	bo.Outfile = out
	bo.Splitting = false
	bo.Metafile = false
	bo.Write = false
	bo.Plugins = plugins
	bo.Stdin = &api.StdinOptions{
		Contents:   epochEntrySource(specs),
		ResolveDir: filepath.Dir(testFile),
		Sourcefile: filepath.Base(testFile) + ".epoch.ts",
		Loader:     api.LoaderTS,
	}
	res := api.Build(bo)
	if len(res.Errors) > 0 {
		return fmt.Errorf("%s", formatMessages(res.Errors))
	}
	if err := os.MkdirAll(filepath.Dir(out), 0o755); err != nil {
		return err
	}
	for _, f := range res.OutputFiles {
		if f.Path == "" || !strings.HasSuffix(f.Path, ".mjs") {
			continue
		}
		// Not armed: the epoch bundle is thrown away whole at the next reset, and
		// an arm here would re-run the previous epoch's modules in place.
		body := configurableExports(f.Contents)
		tmp := fmt.Sprintf("%s.%d.tmp", out, os.Getpid())
		if err := os.WriteFile(tmp, body, 0o644); err != nil {
			return err
		}
		if err := os.Rename(tmp, out); err != nil {
			os.Remove(tmp)
			return err
		}
	}
	return nil
}
