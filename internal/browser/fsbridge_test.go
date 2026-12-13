package browser

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

// The page's node:fs and its process.cwd() are one boundary and one directory.
// These tests hold both halves without a browser: the page's own handler is a
// net/http handler, so a request to it is the whole round trip a test makes.

// newPage serves a page rooted at root and returns it with its server.
func newPage(t *testing.T, root string) (*Page, *httptest.Server) {
	t.Helper()
	p := &Page{root: root}
	srv := httptest.NewServer(p)
	t.Cleanup(srv.Close)
	return p, srv
}

// fsCall is one node:fs call as the page's fs.js makes it: a POST with the op
// and its arguments, answered with {value} or {error}.
func fsCall(t *testing.T, srv *httptest.Server, op string, args ...any) map[string]any {
	t.Helper()
	body, err := json.Marshal(map[string]any{"op": op, "args": args})
	if err != nil {
		t.Fatal(err)
	}
	res, err := http.Post(srv.URL+"/__fs", "application/json", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(res.Body)
	if err != nil {
		t.Fatal(err)
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatalf("%s: %q is not JSON: %v", op, raw, err)
	}
	return out
}

func TestFSBridgeReadsInsideRoot(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "a.txt"), []byte("hello"), 0o644); err != nil {
		t.Fatal(err)
	}
	_, srv := newPage(t, root)

	// Absolute, as a test that built its path from process.cwd() has it.
	abs := filepath.Join(root, "a.txt")
	if got := fsCall(t, srv, "readFileSync", abs, "utf8"); got["value"] != "hello" {
		t.Errorf("readFileSync(%q) = %v, want hello (%v)", abs, got["value"], got["error"])
	}
	// Relative, as the same test writes it after a chdir — and as the page's
	// own shim leaves it: joined with the root, not with the bridge's cwd.
	if got := fsCall(t, srv, "readFileSync", "a.txt", "utf8"); got["value"] != "hello" {
		t.Errorf("readFileSync(a.txt) = %v, want hello (%v)", got["value"], got["error"])
	}
}

// A refusal has to name the path that was asked for. Before this the bridge
// answered a read outside the project with `aetox fs bridge:  is outside the
// project`, which names nothing the person can look up in their test.
func TestFSBridgeOutsideRootNamesThePath(t *testing.T) {
	root := t.TempDir()
	outside := t.TempDir()
	if root == outside {
		t.Fatal("two temp dirs are the same dir")
	}
	_, srv := newPage(t, root)

	cases := []struct {
		name string
		op   string
		path string
	}{
		{"read of an absolute path outside", "readFileSync", filepath.Join(outside, "x.txt")},
		{"relative escape", "readdirSync", "../"},
		// '//x' is absolute to filepath.IsAbs on both platforms — a UNC path on
		// Windows — so it is refused rather than read as a path under the root.
		{"unc", "statSync", "//x"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			got := fsCall(t, srv, c.op, c.path)
			msg, _ := got["error"].(string)
			if msg == "" {
				t.Fatalf("%s(%q) was allowed: %v", c.op, c.path, got["value"])
			}
			if !strings.Contains(msg, c.path) {
				t.Errorf("%s(%q) = %q, want it to name %q", c.op, c.path, msg, c.path)
			}
			if !strings.Contains(msg, "outside the project") {
				t.Errorf("%s(%q) = %q, want it to say the path is outside the project", c.op, c.path, msg)
			}
		})
	}
}

// existsSync is the one call that answers instead of throwing: a test's
// skipIf(!existsSync(fixture)) reads a false, and a path outside the project
// does not exist as far as the page is concerned.
func TestFSBridgeExistsOutsideRootIsFalse(t *testing.T) {
	root := t.TempDir()
	outside := t.TempDir()
	_, srv := newPage(t, root)

	got := fsCall(t, srv, "existsSync", filepath.Join(outside, "x.txt"))
	if _, bad := got["error"]; bad {
		t.Errorf("existsSync outside the root answered an error: %v", got["error"])
	}
	if got["value"] != false {
		t.Errorf("existsSync outside the root = %v, want false", got["value"])
	}
	if got := fsCall(t, srv, "existsSync", "a.txt"); got["value"] != false {
		t.Errorf("existsSync of a file that is not there = %v, want false", got["value"])
	}
	if err := os.WriteFile(filepath.Join(root, "a.txt"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := fsCall(t, srv, "existsSync", "a.txt"); got["value"] != true {
		t.Errorf("existsSync of a file inside the root = %v, want true", got["value"])
	}
}

// process.cwd() in the page is the project root the fs bridge is bounded by,
// written in as a JS string literal. A root with a space, Thai text or a
// backslash in it must survive that: a broken literal there fails the page with
// a syntax error that names no file.
func TestPageCWDIsTheRoot(t *testing.T) {
	base := t.TempDir()
	for _, name := range []string{"plain", "โปรเจกต์ ของ ฉัน"} {
		t.Run(name, func(t *testing.T) {
			root := filepath.Join(base, name)
			if err := os.MkdirAll(root, 0o755); err != nil {
				t.Fatal(err)
			}
			_, srv := newPage(t, root)

			res, err := http.Get(srv.URL + "/")
			if err != nil {
				t.Fatal(err)
			}
			defer res.Body.Close()
			raw, err := io.ReadAll(res.Body)
			if err != nil {
				t.Fatal(err)
			}
			body := string(raw)

			if strings.Contains(body, pageCWD) {
				t.Errorf("the page still holds the %s placeholder", pageCWD)
			}
			const call = "cwd: function () { return "
			const tail = " },"
			want := call + strconv.Quote(filepath.ToSlash(root)) + tail
			if !strings.Contains(body, want) {
				t.Errorf("the page does not answer process.cwd() with %s", want)
			}
			if !strings.Contains(body, "window.process = window.process || {") {
				t.Error("the page no longer keeps window.process = window.process || {...}")
			}
			// The literal is read by V8 in the page, so it has to be one whole
			// string: a JSON decode of it is the same escape rules a path can
			// carry, and it is what proves the Thai text and the space made it.
			start := strings.Index(body, want)
			if start >= 0 {
				value := body[start+len(call) : start+len(want)-len(tail)]
				var got string
				if err := json.Unmarshal([]byte(value), &got); err != nil {
					t.Fatalf("%s is not a whole string literal: %v", value, err)
				}
				if got != filepath.ToSlash(root) {
					t.Errorf("process.cwd() would answer %q, want %q", got, filepath.ToSlash(root))
				}
			}
		})
	}
}

// readdirSync with no options answers bare names, which is what every caller of
// the bridge reads today. The withFileTypes shape below is added beside it, not
// in place of it.
func TestFSBridgeReaddirNamesWithoutOptions(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "sub"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "a.txt"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	_, srv := newPage(t, root)

	got := fsCall(t, srv, "readdirSync", root)
	if e, bad := got["error"]; bad {
		t.Fatalf("readdirSync = %v", e)
	}
	list, ok := got["value"].([]any)
	if !ok {
		t.Fatalf("readdirSync = %#v, want an array of bare names", got["value"])
	}
	names := map[string]bool{}
	for _, v := range list {
		s, ok := v.(string)
		if !ok {
			t.Fatalf("readdirSync entry = %#v, want a bare string name", v)
		}
		names[s] = true
	}
	for _, want := range []string{"sub", "a.txt"} {
		if !names[want] {
			t.Errorf("readdirSync = %v, want it to hold %q", names, want)
		}
	}
}

// withFileTypes answers what vitest reads as a Dirent. guideMap.test.ts failed
// with `entry.isDirectory is not a function` because this op returned strings
// and dropped the options the page was given.
func TestFSBridgeReaddirWithFileTypes(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "sub"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "a.txt"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	_, srv := newPage(t, root)

	got := fsCall(t, srv, "readdirSync", root, true)
	if e, bad := got["error"]; bad {
		t.Fatalf("readdirSync(withFileTypes) = %v", e)
	}
	list, ok := got["value"].([]any)
	if !ok {
		t.Fatalf("readdirSync(withFileTypes) = %#v, want an array of entries", got["value"])
	}
	dirs := map[string]bool{}
	for _, v := range list {
		e, ok := v.(map[string]any)
		if !ok {
			t.Fatalf("readdirSync(withFileTypes) entry = %#v, want {name, dir}", v)
		}
		name, _ := e["name"].(string)
		dir, hasDir := e["dir"].(bool)
		if name == "" || !hasDir {
			t.Fatalf("readdirSync(withFileTypes) entry = %#v, want a name and a bool dir", e)
		}
		dirs[name] = dir
	}
	if dir, seen := dirs["sub"]; !seen || !dir {
		t.Errorf("sub: dir = %v (present %v), want true", dir, seen)
	}
	if dir, seen := dirs["a.txt"]; !seen || dir {
		t.Errorf("a.txt: dir = %v (present %v), want false", dir, seen)
	}
}

// The page's half: /fs.js has to turn those entries into the two predicates
// guideMap.test.ts calls. The Go test cannot run V8 here, so this reads the
// script the page is served and holds the shape it must build.
func TestFSBridgePageReaddirBuildsDirent(t *testing.T) {
	root := t.TempDir()
	_, srv := newPage(t, root)

	res, err := http.Get(srv.URL + "/fs.js")
	if err != nil {
		t.Fatal(err)
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(res.Body)
	if err != nil {
		t.Fatal(err)
	}
	js := string(raw)
	for _, want := range []string{"readdirSync(p, opts)", "opts.withFileTypes", "isDirectory: () => e.dir", "isFile: () => !e.dir"} {
		if !strings.Contains(js, want) {
			t.Errorf("/fs.js does not hold %q: the page's readdirSync would answer strings again", want)
		}
	}
}
