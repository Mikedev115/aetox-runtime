package pkg

// The tests for the second phase: workspaces and `file:` directories are links
// with their dependencies resolved into the same tree, a conflicting peer gets
// the copy its package can actually load, and install scripts run — or do not —
// where the flags say.

import (
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
)

// writeTree writes a package.json and nothing else at dir.
func writeTree(t *testing.T, root, rel, body string) {
	t.Helper()
	writeFile(t, filepath.Join(root, filepath.FromSlash(rel)), body)
}

func TestWorkspacesAreLinkedAndTheirDependenciesHoist(t *testing.T) {
	root := t.TempDir()
	writeTree(t, root, "package.json", `{"name":"root","version":"1.0.0","workspaces":["packages/*"],
		"devDependencies":{"d":"^1.0.0"}}`)
	writeTree(t, root, "packages/a/package.json", `{"name":"a","version":"1.0.0","dependencies":{"b":"^1.0.0"}}`)
	writeTree(t, root, "packages/b/package.json", `{"name":"b","version":"1.0.0","dependencies":{"ms":"^2.0.0"}}`)
	reg, _, c := start(t, map[string]*Packument{
		"ms": pack("ms", "2.1.3", ver("2.1.3", nil)),
		"d":  pack("d", "1.0.0", ver("1.0.0", nil)),
	})

	m, err := ReadManifest(filepath.Join(root, "package.json"))
	if err != nil {
		t.Fatal(err)
	}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	tree.Root = root
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}

	// Both workspaces are links at the root, whether or not anything needs them.
	for _, name := range []string{"a", "b"} {
		n := tree.Nodes["node_modules/"+name]
		if n == nil || !n.Link {
			t.Fatalf("%s is not a link: %v", name, tree.Paths())
		}
		if n.Dir != "packages/"+name {
			t.Errorf("%s links %q", name, n.Dir)
		}
	}
	// a's dependency on b is answered by that link, not by a download.
	if p := tree.Nodes["node_modules/a"].Children["b"]; p != "node_modules/b" {
		t.Errorf("a's edge to b points at %q, want the link", p)
	}
	// b's dependency hoists to the root, as npm hoists a workspace's.
	if n := tree.Nodes["node_modules/ms"]; n == nil || n.Version != "2.1.3" {
		t.Errorf("ms was not hoisted to the root: %v", tree.Paths())
	}
	for _, asked := range reg.requests {
		if asked == "/a" || asked == "/b" {
			t.Errorf("the installer asked the registry for the workspace %s", asked)
		}
	}

	lf := FromTree(tree)
	if got := lf.Packages["node_modules/a"]; got == nil || !got.Link || got.Resolved != "packages/a" {
		t.Fatalf("the lockfile entry for a is %+v", got)
	}
	if got := lf.Packages["packages/a"]; got == nil || got.Version != "1.0.0" {
		t.Fatalf("the lockfile has no entry for the workspace directory: %+v", got)
	}
	if !containsString(lf.Packages[""].Workspaces, "packages/*") {
		t.Errorf("the root entry does not record the workspaces field: %+v", lf.Packages[""].Workspaces)
	}
	if err := lf.CheckSync(m, tree.Workspaces...); err != nil {
		t.Errorf("the lockfile it just wrote does not cover the project: %v", err)
	}
}

func containsString(list []string, want string) bool {
	for _, s := range list {
		if s == want {
			return true
		}
	}
	return false
}

func TestAWorkspaceVersionOutsideTheRangeIsFetched(t *testing.T) {
	root := t.TempDir()
	writeTree(t, root, "package.json", `{"name":"root","workspaces":["packages/*"]}`)
	writeTree(t, root, "packages/a/package.json", `{"name":"a","version":"1.0.0","dependencies":{"b":"^1.0.0"}}`)
	writeTree(t, root, "packages/b/package.json", `{"name":"b","version":"2.0.0"}`)
	_, _, c := start(t, map[string]*Packument{"b": pack("b", "1.4.0", ver("1.0.0", nil), ver("1.4.0", nil))})

	m, err := ReadManifest(filepath.Join(root, "package.json"))
	if err != nil {
		t.Fatal(err)
	}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	tree.Root = root
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	if n := tree.Nodes["node_modules/b"]; n == nil || !n.Link || n.Version != "2.0.0" {
		t.Errorf("the workspace link is not at the root: %v", tree.Paths())
	}
	nested := tree.Nodes["packages/a/node_modules/b"]
	if nested == nil || nested.Version != "1.4.0" || nested.Link {
		t.Fatalf("a's copy of b is %+v; want 1.4.0 from the registry, tree %v", nested, tree.Paths())
	}
}

func TestWorkspacesFieldInItsObjectSpelling(t *testing.T) {
	root := t.TempDir()
	writeTree(t, root, "package.json", `{"name":"root","workspaces":{"packages":["apps/*","!apps/skip"]}}`)
	writeTree(t, root, "apps/one/package.json", `{"name":"one","version":"1.0.0"}`)
	writeTree(t, root, "apps/two/package.json", `{"name":"two","version":"2.0.0"}`)
	writeTree(t, root, "apps/skip/package.json", `{"name":"skip","version":"1.0.0"}`)
	writeTree(t, root, "apps/deep/nested/package.json", `{"name":"nested","version":"1.0.0"}`)
	m, err := ReadManifest(filepath.Join(root, "package.json"))
	if err != nil {
		t.Fatal(err)
	}
	pats, err := m.WorkspacePatterns()
	if err != nil {
		t.Fatal(err)
	}
	ws, err := ExpandWorkspaces(root, pats)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, w := range ws {
		got = append(got, w.Dir)
	}
	sort.Strings(got)
	want := "apps/one,apps/two"
	if strings.Join(got, ",") != want {
		t.Fatalf("workspaces are %v, want %s", got, want)
	}
}

func TestAFileDependencyIsLinkedAndResolved(t *testing.T) {
	root := t.TempDir()
	writeTree(t, root, "package.json", `{"name":"root","dependencies":{"loc":"file:./vendor/loc"}}`)
	writeTree(t, root, "vendor/loc/package.json", `{"name":"loc","version":"0.2.0","dependencies":{"ms":"^2.0.0"}}`)
	_, _, c := start(t, map[string]*Packument{"ms": pack("ms", "2.1.3", ver("2.1.3", nil))})

	m, err := ReadManifest(filepath.Join(root, "package.json"))
	if err != nil {
		t.Fatal(err)
	}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	tree.Root = root
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	n := tree.Nodes["node_modules/loc"]
	if n == nil || !n.Link || n.Dir != "vendor/loc" || n.Version != "0.2.0" {
		t.Fatalf("the file: dependency is %+v; tree %v", n, tree.Paths())
	}
	if tree.Nodes["node_modules/ms"] == nil {
		t.Errorf("the linked package's dependency was not resolved: %v", tree.Paths())
	}
	lf := FromTree(tree)
	if got := lf.Packages["vendor/loc"]; got == nil || got.Version != "0.2.0" {
		t.Errorf("the lockfile has no entry for the linked directory: %+v", got)
	}
	if err := lf.CheckSync(m); err != nil {
		t.Errorf("the lockfile does not cover the file: dependency: %v", err)
	}
}

func TestALocalPathWithoutTheFilePrefix(t *testing.T) {
	root := t.TempDir()
	writeTree(t, root, "package.json", `{"name":"root","dependencies":{"loc":"../shared"}}`)
	writeTree(t, root, "../shared/package.json", `{"name":"loc","version":"0.3.0"}`)
	m, err := ReadManifest(filepath.Join(root, "package.json"))
	if err != nil {
		t.Fatal(err)
	}
	_, _, c := start(t, map[string]*Packument{})
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	tree.Root = root
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	n := tree.Nodes["node_modules/loc"]
	if n == nil || !n.Link || n.Dir != "../shared" {
		t.Fatalf("the path dependency is %+v; tree %v", n, tree.Paths())
	}
}

func TestAConflictingPeerGetsTheCopyItsPackageCanLoad(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", peerVer("1.0.0", "p", "^1.0.0")),
		"b": pack("b", "1.0.0", peerVer("1.0.0", "p", "^2.0.0")),
		"p": pack("p", "2.1.0", ver("1.0.0", nil), ver("1.9.0", nil), ver("2.1.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0", "b": "^1.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	root := tree.Nodes["node_modules/p"]
	nested := tree.Nodes["node_modules/b/node_modules/p"]
	if root == nil || root.Version != "1.9.0" {
		t.Fatalf("the root peer is %+v, want 1.9.0", root)
	}
	if nested == nil || nested.Version != "2.1.0" {
		t.Fatalf("b has no copy of its own: %v", tree.Paths())
	}
	if !nested.Peer {
		t.Error("the nested copy is not marked as a peer")
	}
	if done, found := tree.peerState("node_modules/b", "p", "^2.0.0"); !done || !found {
		t.Error("b is still not satisfied by the copy beside it")
	}
	if done, _ := tree.peerState("node_modules/a", "p", "^1.0.0"); !done {
		t.Error("a lost its satisfying peer")
	}
}

// peerVer is a version that requires one peer.
func peerVer(v, name, rangeSpec string) Version {
	return Version{
		Version:          v,
		PeerDependencies: map[string]string{name: rangeSpec},
		Dist:             mustJSON(Dist{Tarball: "https://registry.example/" + v + ".tgz"}),
	}
}

func TestTheNearestCopyDecidesWhetherAPeerIsSatisfied(t *testing.T) {
	// x holds its own p@2.0.0 beside it while the root holds p@1.9.0, so the
	// copy x would load is the 2.0.0 one — and x's peer wants ^1.
	_, _, c := start(t, map[string]*Packument{
		"x": pack("x", "1.0.0", Version{
			Version:          "1.0.0",
			Dependencies:     map[string]string{"p": "^2.0.0"},
			PeerDependencies: map[string]string{"p": "^1.0.0"},
			Dist:             mustJSON(Dist{Tarball: "https://registry.example/x.tgz"}),
		}),
		"p": pack("p", "2.0.0", ver("1.9.0", nil), ver("2.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"x": "^1.0.0", "p": "^1.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	done, found := tree.peerState("node_modules/x", "p", "^1.0.0")
	if !found {
		t.Fatal("the peer name is not in the tree at all")
	}
	if done {
		t.Errorf("x was called satisfied by a copy it cannot load: %v", tree.Paths())
	}
}

func TestAnOptionalPeerThatIsPresentButWrongGetsACopy(t *testing.T) {
	_, _, c := start(t, map[string]*Packument{
		"a": pack("a", "1.0.0", Version{
			Version:              "1.0.0",
			PeerDependencies:     map[string]string{"p": "^2.0.0"},
			PeerDependenciesMeta: map[string]PeerMeta{"p": {Optional: true}},
			Dist:                 mustJSON(Dist{Tarball: "https://registry.example/a.tgz"}),
		}),
		"p": pack("p", "2.0.0", ver("1.0.0", nil), ver("2.0.0", nil)),
	})
	m := &Manifest{Name: "proj", Dependencies: map[string]string{"a": "^1.0.0", "p": "^1.0.0"}}
	tree := NewTree(m, NewResolver(c, &Overrides{}))
	if err := tree.Build(); err != nil {
		t.Fatal(err)
	}
	nested := tree.Nodes["node_modules/a/node_modules/p"]
	if nested == nil || nested.Version != "2.0.0" {
		t.Fatalf("an optional peer that is present but wrong got no copy: %v", tree.Paths())
	}
}

func TestClearingNodeModulesDoesNotFollowALink(t *testing.T) {
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"proj"}`)
	pkgDir := filepath.Join(root, "packages", "b")
	writeFile(t, filepath.Join(pkgDir, "package.json"), `{"name":"b","version":"1.0.0"}`)
	writeFile(t, filepath.Join(pkgDir, "here.txt"), "keep me\n")
	lf := &Lockfile{LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":               {Name: "proj"},
		"node_modules/b": {Link: true, Resolved: "packages/b"},
		"packages/b":     {Name: "b", Version: "1.0.0"},
	}}
	if _, err := Link(lf, &fakeFetcher{}, LinkOptions{Root: root}); err != nil {
		t.Fatal(err)
	}
	// A second install clears what the first left; the package it linked to
	// must still be there afterwards.
	if _, err := Link(lf, &fakeFetcher{}, LinkOptions{Root: root}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(pkgDir, "here.txt")); err != nil {
		t.Fatalf("clearing node_modules deleted the linked package's files: %v", err)
	}
}
