package pkg

// The tests hold the resolver to npm's answers on the cases that decide a tree:
// which version a range gets, where a conflict forces a nested copy, what an
// override reaches, which packages a platform refuses, and what --frozen
// refuses. The registry is an httptest server: no test reaches the network.

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"testing"
	"time"
)

// registry serves packuments and counts what it was asked for.
type registry struct {
	mu       sync.Mutex
	packs    map[string]*Packument
	requests []string
	fail429  int // how many 429s to answer before the document
	etags    bool
}

func (r *registry) ServeHTTP(w http.ResponseWriter, req *http.Request) {
	name := strings.TrimPrefix(req.URL.Path, "/")
	r.mu.Lock()
	r.requests = append(r.requests, req.URL.Path)
	fail := r.fail429
	if fail > 0 {
		r.fail429--
	}
	p, ok := r.packs[name]
	r.mu.Unlock()
	if fail > 0 {
		w.Header().Set("Retry-After", "1")
		w.WriteHeader(http.StatusTooManyRequests)
		return
	}
	if !ok {
		http.Error(w, `{"error":"Not found"}`, http.StatusNotFound)
		return
	}
	b, err := json.Marshal(p)
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	if r.etags {
		sum := fmt.Sprintf(`"%x"`, len(b)*2654435761)
		if req.Header.Get("If-None-Match") == sum {
			w.WriteHeader(http.StatusNotModified)
			return
		}
		w.Header().Set("ETag", sum)
	}
	w.Header().Set("Content-Type", "application/json")
	w.Write(b)
}

func (r *registry) count() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return len(r.requests)
}

// start serves the registry and returns a client pointed at it.
func start(t *testing.T, packs map[string]*Packument) (*registry, *httptest.Server, *Client) {
	t.Helper()
	reg := &registry{packs: packs}
	srv := httptest.NewServer(reg)
	t.Cleanup(srv.Close)
	c := NewClient(t.TempDir(), srv.URL)
	c.Sleep = func(time.Duration) {}
	return reg, srv, c
}

// ver is one published version: a tarball URL npm would publish and whatever
// else the case needs.
func ver(v string, deps map[string]string) Version {
	d := Dist{Tarball: "https://registry.example/" + v + ".tgz", Integrity: "sha512-AAAA"}
	b, _ := json.Marshal(d)
	return Version{Version: v, Dependencies: deps, Dist: b}
}

func pack(name, latest string, versions ...Version) *Packument {
	p := &Packument{Name: name, DistTags: map[string]string{"latest": latest}, Versions: map[string]Version{}}
	for _, v := range versions {
		p.Versions[v.Version] = v
	}
	return p
}

func TestPickIsTheHighestVersionTheRangeAccepts(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "2.0.0",
			ver("1.0.0", nil), ver("1.1.4", nil), ver("1.2.0-beta.1", nil),
			ver("2.0.0", nil), ver("2.1.0-rc.1", nil)),
	})
	r := NewResolver(c, &Overrides{})
	cases := []struct{ spec, want string }{
		{"^1.0.0", "1.1.4"},             // a prerelease is not a candidate
		{"~1.0.0", "1.0.0"},             // tilde pins the minor
		{"*", "2.0.0"},                  // star takes the highest release
		{"2", "2.0.0"},                  // a bare major
		{"^1.2.0-beta", "1.2.0-beta.1"}, // a prerelease range reaches its own prereleases
		{"latest", "2.0.0"},             // a dist-tag
		{"=1.1.4", "1.1.4"},
		{"1.x", "1.1.4"},
	}
	for _, tc := range cases {
		rec, _, err := r.Pick("proj", "a", tc.spec)
		if err != nil {
			t.Errorf("%s: %v", tc.spec, err)
			continue
		}
		if rec.Version != tc.want {
			t.Errorf("%s resolved to %s, want %s", tc.spec, rec.Version, tc.want)
		}
	}
}

func TestPickRefusesWhatItCannotInstall(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{"a": pack("a", "1.0.0", ver("1.0.0", nil))})
	r := NewResolver(c, &Overrides{})
	for _, spec := range []string{"git+https://x/y.git", "npm:other@^1", "http://x/y.tgz", "link:../a", "patch:a@1.0.0#x"} {
		_, _, err := r.Pick("proj", "a", spec)
		if err == nil {
			t.Errorf("%s was accepted, want a refusal naming what is missing", spec)
			continue
		}
		var unsupported *UnsupportedSpecError
		if !asError(err, &unsupported) {
			t.Errorf("%s: %v is not an UnsupportedSpecError", spec, err)
		}
	}
}

func asError(err error, target **UnsupportedSpecError) bool {
	u, ok := err.(*UnsupportedSpecError)
	if ok {
		*target = u
	}
	return ok
}

func TestPickRefusesAPackageTheRegistryDoesNotHave(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{})
	r := NewResolver(c, &Overrides{})
	_, _, err := r.Pick("proj", "missing", "^1.0.0")
	if err == nil || !strings.Contains(err.Error(), "not found") {
		t.Fatalf("want a not-found error, got %v", err)
	}
}

func TestOverridesReachTheWholeGraph(t *testing.T) {
	reg, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", ver("1.0.0", map[string]string{"b": "^1.0.0"})),
		"b": pack("b", "1.0.0", ver("1.0.0", nil), ver("2.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0", "b": "^1.0.0"}}
	m.Overrides = json.RawMessage(`{"b": "2.0.0"}`)
	ov, err := ParseOverrides(m)
	if err != nil {
		t.Fatal(err)
	}
	tree := NewTree(m, NewResolver(c, ov))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	for _, p := range []string{"node_modules/b", "node_modules/a"} {
		if tree.Nodes[p] == nil {
			t.Fatalf("no %s in the tree", p)
		}
	}
	if got := tree.Nodes["node_modules/b"].Version; got != "2.0.0" {
		t.Errorf("b is %s, want the override 2.0.0", got)
	}
	if len(tree.Nodes) != 2 {
		t.Errorf("the override should leave one b, tree holds %d nodes: %v", len(tree.Nodes), tree.Paths())
	}
	if reg.count() == 0 {
		t.Error("no request reached the registry")
	}
}

func TestOverridesHonourAKeyThatNamesARange(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"b": pack("b", "1.0.0", ver("1.0.0", nil), ver("1.5.0", nil), ver("2.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"b": "^1.0.0"}}
	m.Overrides = json.RawMessage(`{"b@^1": "1.5.0"}`)
	ov, err := ParseOverrides(m)
	if err != nil {
		t.Fatal(err)
	}
	r := NewResolver(c, ov)
	rec, _, err := r.Pick("proj", "b", "^1.0.0")
	if err != nil {
		t.Fatal(err)
	}
	if rec.Version != "1.5.0" {
		t.Errorf("b@^1 resolved to %s, want the override 1.5.0", rec.Version)
	}
}

func TestResolutionsAreOverrides(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", ver("1.0.0", nil), ver("1.0.3", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0"}}
	m.Resolutions = json.RawMessage(`{"a": "1.0.0"}`)
	ov, err := ParseOverrides(m)
	if err != nil {
		t.Fatal(err)
	}
	rec, _, err := NewResolver(c, ov).Pick("proj", "a", "^1.0.0")
	if err != nil {
		t.Fatal(err)
	}
	if rec.Version != "1.0.0" {
		t.Errorf("resolutions did not pin a to 1.0.0, got %s", rec.Version)
	}
}

func TestHoistingPutsTheSharedVersionAtTheRoot(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", ver("1.0.0", map[string]string{"b": "^1.0.0"})),
		"b": pack("b", "1.2.0", ver("1.0.0", nil), ver("1.2.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0", "b": "^1.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	if got := tree.Paths(); len(got) != 2 || got[0] != "node_modules/a" || got[1] != "node_modules/b" {
		t.Fatalf("tree is %v, want a and b at the root", got)
	}
}

func TestAConflictKeepsACopyInsideItsDependent(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", ver("1.0.0", map[string]string{"b": "^1.0.0"})),
		"b": pack("b", "2.0.0", ver("1.0.0", nil), ver("2.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0", "b": "^2.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	paths := tree.Paths()
	sort.Strings(paths)
	want := []string{"node_modules/a", "node_modules/a/node_modules/b", "node_modules/b"}
	if strings.Join(paths, ",") != strings.Join(want, ",") {
		t.Fatalf("tree is %v, want %v", paths, want)
	}
	if v := tree.Nodes["node_modules/a/node_modules/b"].Version; v != "1.0.0" {
		t.Errorf("the nested b is %s, want 1.0.0", v)
	}
	if got := tree.Nodes["node_modules/a"].Children["b"]; got != "node_modules/a/node_modules/b" {
		t.Errorf("a's edge to b points at %q, want the nested copy", got)
	}
}

func TestAMissingPeerIsInstalledBesideItsDependent(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", Version{
			Version: "1.0.0", PeerDependencies: map[string]string{"p": "^1.0.0"},
			Dist: mustJSON(Dist{Tarball: "https://registry.example/a.tgz"}),
		}),
		"p": pack("p", "1.1.0", ver("1.1.0", nil), ver("2.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	n := tree.Nodes["node_modules/p"]
	if n == nil {
		t.Fatalf("the peer was not installed; tree is %v", tree.Paths())
	}
	if !n.Peer {
		t.Error("the peer is not marked as one")
	}
	if n.Version != "1.1.0" {
		t.Errorf("peer is %s, want the highest that satisfies ^1.0.0", n.Version)
	}
}

func TestAnOptionalPeerThatIsAbsentIsNotInstalled(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", Version{
			Version: "1.0.0", PeerDependencies: map[string]string{"p": "^1.0.0"},
			PeerDependenciesMeta: map[string]PeerMeta{"p": {Optional: true}},
			Dist:                 mustJSON(Dist{Tarball: "https://registry.example/a.tgz"}),
		}),
		"p": pack("p", "1.0.0", ver("1.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	if _, ok := tree.Nodes["node_modules/p"]; ok {
		t.Errorf("an absent optional peer was installed: %v", tree.Paths())
	}
}

func mustJSON(v any) json.RawMessage {
	b, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	return b
}

func TestPlatformAllows(t *testing.T) {
	win := Platform{OS: "win32", CPU: "x64"}
	cases := []struct {
		name    string
		p       Platform
		os, cpu []string
		allows  bool
	}{
		{"no fields", win, nil, nil, true},
		{"same os and cpu", win, []string{"win32"}, []string{"x64"}, true},
		{"other os", win, []string{"linux"}, []string{"x64"}, false},
		{"other cpu", win, []string{"win32"}, []string{"arm64"}, false},
		{"exclusion only", win, []string{"!linux"}, []string{"!arm64"}, true},
		{"excluded", win, []string{"!win32"}, nil, false},
		{"darwin only", win, []string{"darwin", "linux"}, nil, false},
	}
	for _, tc := range cases {
		if got := tc.p.Allows(tc.os, tc.cpu, nil); got != tc.allows {
			t.Errorf("%s: Allows = %v, want %v", tc.name, got, tc.allows)
		}
	}
}

func TestLinkBuildsTheTreeAndBins(t *testing.T) {
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"proj","version":"1.0.0"}`)
	store := t.TempDir()
	viteDir := makePackage(t, store, "vite", "7.0.0", map[string]string{
		"bin/vite.js":        "#!/usr/bin/env node\n",
		"dist/node/index.js": "module.exports = 1;\n",
		"package.json":       `{"name":"vite","version":"7.0.0","bin":{"vite":"./bin/vite.js"}}`,
	})
	otherDir := makePackage(t, store, "@scope/util", "1.0.0", map[string]string{
		"index.js": "module.exports = 2;\n",
	})
	f := &fakeFetcher{dirs: map[string]string{"vite@7.0.0": viteDir, "@scope/util@1.0.0": otherDir}}
	lf := &Lockfile{
		Name: "proj", Version: "1.0.0", LockfileVersion: LockfileVersion, Requires: true,
		Packages: map[string]*LockPackage{
			"": {Name: "proj", Version: "1.0.0"},
			"node_modules/vite": {
				Name: "vite", Version: "7.0.0", Integrity: "sha512-AAAA",
				Bin: json.RawMessage(`{"vite":"./bin/vite.js"}`),
			},
			"node_modules/@scope/util": {Name: "@scope/util", Version: "1.0.0"},
			"node_modules/fsevents":    {Name: "fsevents", Version: "2.3.3", Optional: true, OS: []string{"darwin"}},
		},
	}
	// A tree that was there before must not survive, as npm ci's does not.
	writeFile(t, filepath.Join(root, "node_modules", "stale", "index.js"), "old")
	st, err := Link(lf, f, LinkOptions{Root: root, Platform: Platform{OS: "win32", CPU: "x64"}})
	if err != nil {
		t.Fatal(err)
	}
	if st.Packages != 2 {
		t.Errorf("linked %d packages, want 2", st.Packages)
	}
	if st.Skipped != 1 {
		t.Errorf("skipped %d, want the darwin-only package", st.Skipped)
	}
	if _, err := os.Stat(filepath.Join(root, "node_modules", "stale")); !os.IsNotExist(err) {
		t.Error("a package from the previous tree survived")
	}
	if _, err := os.Stat(filepath.Join(root, "node_modules", "@scope", "util", "index.js")); err != nil {
		t.Errorf("the scoped package was not linked: %v", err)
	}
	if _, err := os.Stat(filepath.Join(root, "node_modules", ".package-lock.json")); err != nil {
		t.Errorf("no hidden lockfile: %v", err)
	}
	shims, err := os.ReadDir(filepath.Join(root, "node_modules", ".bin"))
	if err != nil {
		t.Fatal(err)
	}
	want := 1
	if runtime.GOOS == "windows" {
		want = 3
	}
	if len(shims) != want {
		t.Errorf(".bin holds %d files, want %d", len(shims), want)
	}
	// The file is a hardlink to the store's copy, not a second copy of it.
	src, _ := os.Stat(filepath.Join(viteDir, "dist", "node", "index.js"))
	dst, _ := os.Stat(filepath.Join(root, "node_modules", "vite", "dist", "node", "index.js"))
	if !os.SameFile(src, dst) {
		t.Error("the linked file is not the store's file")
	}
	if st.Hardlinks == 0 {
		t.Error("no file was hardlinked")
	}
}

func TestLinkFetchesSeveralAtOnceAndStillBuildsTheTree(t *testing.T) {
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"proj"}`)
	store := t.TempDir()
	dirs := map[string]string{}
	pkgs := map[string]*LockPackage{"": {Name: "proj"}}
	for _, n := range []string{"a", "b", "c", "d", "e", "f", "g", "h", "i"} {
		dirs[n+"@1.0.0"] = makePackage(t, store, n, "1.0.0", map[string]string{"index.js": "module.exports = 1;\n"})
		pkgs["node_modules/"+n] = &LockPackage{Name: n, Version: "1.0.0"}
	}
	f := &fakeFetcher{dirs: dirs}
	lf := &Lockfile{LockfileVersion: LockfileVersion, Packages: pkgs}
	st, err := Link(lf, f, LinkOptions{Root: root, Platform: Platform{OS: "win32", CPU: "x64"}, Workers: 4})
	if err != nil {
		t.Fatal(err)
	}
	if st.Packages != len(dirs) {
		t.Errorf("linked %d packages, want %d", st.Packages, len(dirs))
	}
	for name := range dirs {
		p := filepath.Join(root, "node_modules", strings.Split(name, "@")[0], "index.js")
		if _, err := os.Stat(p); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
}

// Two packages can ask for the same bin name. npm keeps the one it meets first
// in lockfile order, and moving the file pass onto a worker pool must not let
// whichever package finished first take the name instead.
func TestLinkGivesAContestedBinNameToTheFirstPackageInLockfileOrder(t *testing.T) {
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"proj"}`)
	store := t.TempDir()
	dirs := map[string]string{}
	pkgs := map[string]*LockPackage{"": {Name: "proj"}}
	for _, n := range []string{"a", "b"} {
		dirs[n+"@1.0.0"] = makePackage(t, store, n, "1.0.0", map[string]string{
			"cli.js":       "#!/usr/bin/env node\n",
			"package.json": `{"name":"` + n + `","version":"1.0.0","bin":{"tool":"./cli.js"}}`,
		})
		pkgs["node_modules/"+n] = &LockPackage{Name: n, Version: "1.0.0", Bin: json.RawMessage(`{"tool":"./cli.js"}`)}
	}
	lf := &Lockfile{LockfileVersion: LockfileVersion, Packages: pkgs}
	if _, err := Link(lf, &fakeFetcher{dirs: dirs}, LinkOptions{Root: root, Workers: 4}); err != nil {
		t.Fatal(err)
	}
	var shim string
	if runtime.GOOS == "windows" {
		b, err := os.ReadFile(filepath.Join(root, "node_modules", ".bin", "tool.cmd"))
		if err != nil {
			t.Fatal(err)
		}
		shim = string(b)
	} else {
		target, err := os.Readlink(filepath.Join(root, "node_modules", ".bin", "tool"))
		if err != nil {
			t.Fatal(err)
		}
		shim = target
	}
	shim = strings.ReplaceAll(shim, `\`, "/")
	if !strings.Contains(shim, "../a/cli.js") {
		t.Errorf(".bin/tool points at %q, want ../a/cli.js: the first package in lockfile order owns the name", shim)
	}
}

func TestLinkPointsAWorkspaceEntryAtItsDirectory(t *testing.T) {
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"proj"}`)
	pkgDir := filepath.Join(root, "packages", "desktop")
	writeFile(t, filepath.Join(pkgDir, "package.json"), `{"name":"@app/desktop","version":"1.0.0"}`)
	writeFile(t, filepath.Join(pkgDir, "index.js"), "module.exports = 1;\n")
	lf := &Lockfile{LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                          {Name: "proj"},
		"node_modules/@app/desktop": {Link: true, Resolved: "packages/desktop"},
		"packages/desktop":          {Name: "@app/desktop", Version: "1.0.0"},
	}}
	st, err := Link(lf, &fakeFetcher{}, LinkOptions{Root: root, Platform: Platform{OS: "win32", CPU: "x64"}})
	if err != nil {
		t.Fatal(err)
	}
	if st.Links != 1 {
		t.Errorf("linked %d directories, want 1", st.Links)
	}
	link := filepath.Join(root, "node_modules", "@app", "desktop")
	body, err := os.ReadFile(filepath.Join(link, "index.js"))
	if err != nil {
		t.Fatalf("the link does not resolve to the package: %v", err)
	}
	if string(body) != "module.exports = 1;\n" {
		t.Errorf("the link holds %q", body)
	}
	info, err := os.Lstat(pkgDir)
	if err != nil || !info.IsDir() {
		t.Fatalf("the package directory is gone: %v", err)
	}
}

func TestLinkRefusesALinkWithNoDirectory(t *testing.T) {
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"proj"}`)
	lf := &Lockfile{LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                          {Name: "proj"},
		"node_modules/@app/desktop": {Link: true},
	}}
	_, err := Link(lf, &fakeFetcher{}, LinkOptions{Root: root, Platform: Platform{OS: "win32", CPU: "x64"}})
	if err == nil || !strings.Contains(err.Error(), "no directory") {
		t.Fatalf("want a refusal naming the missing directory, got %v", err)
	}
}

type fakeFetcher struct {
	mu    sync.Mutex
	dirs  map[string]string
	calls int
}

func (f *fakeFetcher) Ensure(name, version, integrity string) (string, bool, error) {
	f.mu.Lock()
	f.calls++
	f.mu.Unlock()
	d, ok := f.dirs[name+"@"+version]
	if !ok {
		return "", false, fmt.Errorf("no %s@%s in the store", name, version)
	}
	return d, true, nil
}

func makePackage(t *testing.T, store, name, version string, files map[string]string) string {
	t.Helper()
	dir := filepath.Join(store, "packages", filepath.FromSlash(name), version)
	for rel, body := range files {
		writeFile(t, filepath.Join(dir, filepath.FromSlash(rel)), body)
	}
	return dir
}

func writeFile(t *testing.T, p, body string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestPkgDirNameKeepsTheScope(t *testing.T) {
	cases := map[string]string{
		"node_modules/vite":                    "vite",
		"node_modules/@adobe/css-tools":        "@adobe/css-tools",
		"node_modules/a/node_modules/@scope/b": "@scope/b",
		"node_modules/a/node_modules/b":        "b",
	}
	for p, want := range cases {
		if got := pkgDirName(p); got != want {
			t.Errorf("%s names %q, want %q", p, got, want)
		}
	}
}

func TestLockfileRoundTripsAndChecksSync(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, LockFileName)
	lf := &Lockfile{
		Name: "proj", Version: "1.0.0", LockfileVersion: LockfileVersion, Requires: true,
		Packages: map[string]*LockPackage{
			"":                              {Name: "proj", Version: "1.0.0", Dependencies: map[string]string{"a": "^1.2.0"}},
			"node_modules/a":                {Name: "a", Version: "1.2.3", Integrity: "sha512-AAAA", Resolved: "https://registry.example/a-1.2.3.tgz"},
			"node_modules/a/node_modules/b": {Name: "b", Version: "2.0.0", Integrity: "sha512-BBBB"},
		},
	}
	if err := WriteLockfile(p, lf); err != nil {
		t.Fatal(err)
	}
	back, err := ReadLockfile(p)
	if err != nil {
		t.Fatal(err)
	}
	if len(back.Packages) != len(lf.Packages) {
		t.Fatalf("read back %d packages, wrote %d", len(back.Packages), len(lf.Packages))
	}
	if back.Packages["node_modules/a/node_modules/b"].Version != "2.0.0" {
		t.Error("the nested copy did not survive the round trip")
	}
	if err := back.CheckSync(&Manifest{Dependencies: map[string]string{"a": "^1.2.0"}}); err != nil {
		t.Errorf("a satisfied manifest was refused: %v", err)
	}
	if err := back.CheckSync(&Manifest{Dependencies: map[string]string{"a": "^2.0.0"}}); err == nil {
		t.Error("a range the lockfile does not satisfy was accepted")
	}
	if err := back.CheckSync(&Manifest{Dependencies: map[string]string{"c": "^1.0.0"}}); err == nil {
		t.Error("a dependency the lockfile lacks was accepted")
	}
}

func TestReadLockfileRefusesAPathOutsideNodeModules(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, "package-lock.json")
	body := `{"lockfileVersion":3,"packages":{"":{},"node_modules/../../etc":{ "version":"1.0.0"}}}`
	if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := ReadLockfile(p); err == nil {
		t.Fatal("a climbing path was accepted")
	}
}

func TestPackumentsAreCachedAndRevalidated(t *testing.T) {
	reg, srv, _ := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", ver("1.0.0", nil)),
	})
	reg.etags = true
	dir := t.TempDir()
	c := NewClient(dir, srv.URL)
	c.Sleep = func(time.Duration) {}
	if _, err := c.Packument("a"); err != nil {
		t.Fatal(err)
	}
	if got := reg.count(); got != 1 {
		t.Fatalf("first read made %d requests, want 1", got)
	}
	// A second run over the same store reads the cache and asks nothing.
	c2 := NewClient(dir, srv.URL)
	c2.Sleep = func(time.Duration) {}
	if _, err := c2.Packument("a"); err != nil {
		t.Fatal(err)
	}
	if got := reg.count(); got != 1 {
		t.Fatalf("a fresh cache still made %d requests", got-1)
	}
	if c2.Hits != 1 {
		t.Errorf("cache hit not counted (Hits=%d)", c2.Hits)
	}
	// An old document is revalidated, and a 304 is not a refetch.
	c3 := NewClient(dir, srv.URL)
	c3.Sleep = func(time.Duration) {}
	c3.TTL = 0
	if _, err := c3.Packument("a"); err != nil {
		t.Fatal(err)
	}
	if got := reg.count(); got != 2 {
		t.Fatalf("revalidation made %d requests in all, want 2", got)
	}
	if c3.Revalidated != 1 {
		t.Errorf("the 304 was not counted (Revalidated=%d)", c3.Revalidated)
	}
}

func TestARetriedRequestIsNotLost(t *testing.T) {
	reg, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", ver("1.0.0", nil)),
	})
	reg.fail429 = 1
	if _, err := c.Packument("a"); err != nil {
		t.Fatal(err)
	}
	if got := reg.count(); got != 2 {
		t.Fatalf("made %d requests, want one 429 and one retry", got)
	}
}

func TestAMalformedVersionDoesNotHideTheRest(t *testing.T) {
	body := `{
		"name": "old",
		"dist-tags": {"latest": "2.0.0"},
		"versions": {
			"0.0.1": {"version": "0.0.1", "engines": ["node >= 0.4"]},
			"2.0.0": {"version": "2.0.0", "dist": {"tarball": "https://registry.example/old-2.0.0.tgz"}}
		}
	}`
	p, err := parsePackument("old", []byte(body))
	if err != nil {
		t.Fatalf("a 2011 record took the whole package down: %v", err)
	}
	if p.Skipped != 1 {
		t.Errorf("skipped %d versions, want 1", p.Skipped)
	}
	if _, ok := p.Versions["2.0.0"]; !ok {
		t.Error("the readable version was dropped")
	}
}

func TestReadManifestSeesWorkspaces(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, "package.json")
	writeFile(t, p, `{"name":"p","workspaces":["a"]}`)
	m, err := ReadManifest(p)
	if err != nil {
		t.Fatal(err)
	}
	if !m.HasWorkspaces() {
		t.Error("workspaces were not seen")
	}
}

// unused keeps the io import honest if a later case stops needing it.
var _ = io.Discard
