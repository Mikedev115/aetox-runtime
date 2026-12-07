// Command napi-symbols turns Node's own N-API headers into the list of symbols
// this runtime has to export, so the surface is read from the source that owns
// it instead of typed out by hand.
//
// The headers are vendored in rust/napi/include (the same tag as the node this
// project measures against). `-check` fails when the checked-in list no longer
// matches them, which is the only way the list can be trusted later.
package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

const napiVersion = 10 // Node 22.14.0+ carries N-API 10 (node n-api version matrix)

type symbol struct {
	Name         string `json:"name"`
	Version      int    `json:"version"`
	Experimental bool   `json:"experimental,omitempty"`
	Header       string `json:"header"`
}

type symbols struct {
	Source      string   `json:"source"`
	NAPIversion int      `json:"napiVersion"`
	Count       int      `json:"count"`
	Symbols     []symbol `json:"symbols"`
}

type guard struct {
	version      int
	experimental bool
	prevVersion  int
	prevExp      bool
	active       bool
}

func main() {
	dir := flag.String("dir", "rust/napi/include", "folder holding the vendored Node headers")
	out := flag.String("out", "rust/napi/symbols.json", "list to write, or compare against with -check")
	check := flag.Bool("check", false, "compare instead of writing; exit 1 on drift")
	flag.Parse()

	got, err := collect(*dir)
	if err != nil {
		fail(err)
	}
	blob, err := json.MarshalIndent(got, "", "  ")
	if err != nil {
		fail(err)
	}
	blob = append(blob, '\n')

	if *check {
		old, err := os.ReadFile(*out)
		if err != nil {
			fail(fmt.Errorf("%s: %w (run the generator to create it)", *out, err))
		}
		if string(old) != string(blob) {
			fail(fmt.Errorf("%s has drifted from %s — regenerate it", *out, *dir))
		}
		fmt.Printf("napi symbols: %d, in sync with %s\n", got.Count, *dir)
		return
	}
	if err := os.MkdirAll(filepath.Dir(*out), 0o755); err != nil {
		fail(err)
	}
	if err := os.WriteFile(*out, blob, 0o644); err != nil {
		fail(err)
	}
	fmt.Printf("napi symbols: %d written to %s\n", got.Count, *out)
}

func fail(err error) {
	fmt.Fprintln(os.Stderr, "napi-symbols:", err)
	os.Exit(1)
}

func collect(dir string) (symbols, error) {
	names := []string{"js_native_api.h", "node_api.h"}
	seen := map[string]symbol{}
	for _, name := range names {
		text, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil {
			return symbols{}, err
		}
		for _, s := range parse(string(text), name) {
			if old, ok := seen[s.Name]; ok && old.Version >= s.Version {
				continue
			}
			seen[s.Name] = s
		}
	}
	list := make([]symbol, 0, len(seen))
	for _, s := range seen {
		if s.Version > napiVersion {
			continue
		}
		list = append(list, s)
	}
	sort.Slice(list, func(i, j int) bool { return list[i].Name < list[j].Name })
	return symbols{
		Source:      "nodejs/node v22.23.2 src/js_native_api.h + src/node_api.h",
		NAPIversion: napiVersion,
		Count:       len(list),
		Symbols:     list,
	}, nil
}

// parse walks one header, carrying the `#if NAPI_VERSION >= n` and
// `#ifdef NAPI_EXPERIMENTAL` guards so each symbol knows the version it needs.
// The two-line form `NAPI_EXTERN napi_status NAPI_CDECL` / `napi_foo(` is why
// a declaration is accumulated until its first `(`.
func parse(text, header string) []symbol {
	lines := strings.Split(text, "\n")
	version := 1
	experimental := false
	var stack []guard
	var buf strings.Builder
	inDecl := false
	var out []symbol

	for _, line := range lines {
		trimmed := strings.TrimSpace(line)
		switch {
		case strings.HasPrefix(trimmed, "#if"):
			g := guard{active: true, prevVersion: version, prevExp: experimental}
			switch {
			case strings.HasPrefix(trimmed, "#ifdef NAPI_EXPERIMENTAL"):
				g.experimental = true
				experimental = true
			case strings.HasPrefix(trimmed, "#if NAPI_VERSION >="):
				var n int
				if _, err := fmt.Sscanf(trimmed, "#if NAPI_VERSION >= %d", &n); err == nil {
					g.version = n
					if n > version {
						version = n
					}
				}
			}
			stack = append(stack, g)
		case strings.HasPrefix(trimmed, "#else"):
			if len(stack) > 0 {
				top := &stack[len(stack)-1]
				version = top.prevVersion
				experimental = top.prevExp
				if top.experimental {
					experimental = false
				}
			}
		case strings.HasPrefix(trimmed, "#endif"):
			if len(stack) > 0 {
				top := stack[len(stack)-1]
				stack = stack[:len(stack)-1]
				version = top.prevVersion
				experimental = top.prevExp
			}
		}

		if !inDecl {
			if !strings.Contains(trimmed, "NAPI_EXTERN") || strings.HasPrefix(trimmed, "#define") {
				continue
			}
			inDecl = true
			buf.Reset()
		}
		buf.WriteString(line)
		buf.WriteString(" ")
		if i := strings.Index(buf.String(), "("); i >= 0 {
			head := buf.String()[:i]
			fields := strings.Fields(head)
			if len(fields) > 0 {
				name := fields[len(fields)-1]
				if strings.HasPrefix(name, "napi_") || strings.HasPrefix(name, "node_api_") {
					out = append(out, symbol{
						Name:         name,
						Version:      version,
						Experimental: experimental,
						Header:       header,
					})
				}
			}
			inDecl = false
		}
	}
	return out
}
