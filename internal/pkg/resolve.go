package pkg

// Resolution: which version an edge gets, and where its directory goes.
//
// npm's answer to the first is "the highest published version the range
// accepts, never a prerelease unless the range asks for one" — that is what
// github.com/Masterminds/semver/v3 checks, so the selection is a filter over
// the packument and a maximum, not a hand-written range parser.
//
// Its answer to the second is hoisting: a package goes as high in the tree as
// the names already claimed there allow, so a project with no conflicts gets
// one flat node_modules. The placement below is that rule as a walk from the
// root down to the dependent, which reproduces npm's tree for a graph whose
// conflicts are local (the ordinary case, and what a lockfile records).

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"

	"github.com/Masterminds/semver/v3"

	"github.com/aetox/aetox-runtime/internal/pkg/report"
)

// pkgVersionRE is the shape of a version as a lockfile may carry it.
var pkgVersionRE = regexp.MustCompile(`^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$`)

// Manifest is a project's package.json, as far as an install reads it.
type Manifest struct {
	Name                 string            `json:"name"`
	Version              string            `json:"version"`
	Dependencies         map[string]string `json:"dependencies"`
	DevDependencies      map[string]string `json:"devDependencies"`
	OptionalDependencies map[string]string `json:"optionalDependencies"`
	PeerDependencies     map[string]string `json:"peerDependencies"`
	Overrides            json.RawMessage   `json:"overrides"`
	Resolutions          json.RawMessage   `json:"resolutions"`
	Workspaces           json.RawMessage   `json:"workspaces"`
	PackageManager       string            `json:"packageManager"`
}

// ReadManifest reads a package.json.
func ReadManifest(p string) (*Manifest, error) {
	b, err := os.ReadFile(p)
	if err != nil {
		return nil, fmt.Errorf("read %s: %v", p, err)
	}
	var m Manifest
	if err := json.Unmarshal(b, &m); err != nil {
		return nil, fmt.Errorf("%s is not JSON: %v", p, err)
	}
	return &m, nil
}

// HasWorkspaces reports whether the project declares any.
func (m *Manifest) HasWorkspaces() bool {
	w := strings.TrimSpace(string(m.Workspaces))
	return w != "" && w != "null" && w != "[]"
}

// UnsupportedSpecError names a dependency spec this phase cannot install.
type UnsupportedSpecError struct {
	Name string
	Spec string
	Why  string
}

func (e *UnsupportedSpecError) Error() string {
	return fmt.Sprintf("%s@%s: %s", e.Name, e.Spec, e.Why)
}

// Overrides is the project's say over which version a range resolves to: npm's
// "overrides" and the "resolutions" field other package managers wrote, which
// npm projects carry along and npm honours.
type Overrides struct {
	global map[string]rule
	scoped map[string]map[string]rule // parent package -> child name -> rule
}

type rule struct {
	ifSpec string // the version or range the key scoped the rule to, if any
	use    string // what the edge resolves to instead
}

// ParseOverrides reads both fields. npm's "overrides" may nest one level
// ({"a": {"b": "1.0.0"}} = b under a), and a key may pin the version it applies
// to ("a@^2": "2.1.0"). "resolutions" spells the same thing with "a/b".
func ParseOverrides(m *Manifest) (*Overrides, error) {
	o := &Overrides{global: map[string]rule{}, scoped: map[string]map[string]rule{}}
	if len(m.Overrides) > 0 {
		var raw map[string]json.RawMessage
		if err := json.Unmarshal(m.Overrides, &raw); err != nil {
			return nil, fmt.Errorf("package.json overrides: %v", err)
		}
		for _, key := range sortedRawKeys(raw) {
			name, ifSpec := splitOverrideKey(key)
			var nested map[string]json.RawMessage
			if err := json.Unmarshal(raw[key], &nested); err == nil && len(nested) > 0 {
				for _, child := range sortedRawKeys(nested) {
					var use string
					if err := json.Unmarshal(nested[child], &use); err != nil {
						return nil, fmt.Errorf("package.json overrides.%s.%s: want a version, got %s", key, child, string(nested[child]))
					}
					o.setScoped(name, child, use)
				}
				continue
			}
			var use string
			if err := json.Unmarshal(raw[key], &use); err != nil {
				return nil, fmt.Errorf("package.json overrides.%s: want a version, got %s", key, string(raw[key]))
			}
			o.setGlobal(name, ifSpec, use)
		}
	}
	if len(m.Resolutions) > 0 {
		var raw map[string]string
		if err := json.Unmarshal(m.Resolutions, &raw); err != nil {
			return nil, fmt.Errorf("package.json resolutions: %v", err)
		}
		for _, key := range sortedKeys(raw) {
			if parent, child, ok := strings.Cut(key, "/"); ok {
				o.setScoped(parent, child, raw[key])
				continue
			}
			o.setGlobal(key, "", raw[key])
		}
	}
	return o, nil
}

func (o *Overrides) setGlobal(name, ifSpec, use string) {
	name, ifSpec = splitOverrideKey(name)
	o.global[name] = rule{ifSpec: ifSpec, use: use}
}

func (o *Overrides) setScoped(parent, child, use string) {
	if o.scoped[parent] == nil {
		o.scoped[parent] = map[string]rule{}
	}
	o.scoped[parent][child] = rule{use: use}
}

// splitOverrideKey splits "name@range" into the two. A scoped name keeps its
// own "@", which is why the split looks for the last one.
func splitOverrideKey(key string) (string, string) {
	if i := strings.LastIndex(key, "@"); i > 0 {
		return key[:i], key[i+1:]
	}
	return key, ""
}

// lookup finds the rule that governs an edge from parent to name, the scoped
// one winning over the global one.
func (o *Overrides) lookup(parent, name string) (rule, bool) {
	if o == nil {
		return rule{}, false
	}
	if m, ok := o.scoped[parent]; ok {
		if r, ok := m[name]; ok {
			return r, true
		}
	}
	r, ok := o.global[name]
	return r, ok
}

func sortedRawKeys(m map[string]json.RawMessage) []string {
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

// Resolver turns edges into versions: one packument request per package name
// per run, one decision per (name, spec) pair.
type Resolver struct {
	Client    *Client
	Overrides *Overrides

	picks map[string]*pick
}

type pick struct {
	rec  *Version
	dist Dist
}

// NewResolver returns a resolver reading from c and applying o.
func NewResolver(c *Client, o *Overrides) *Resolver {
	return &Resolver{Client: c, Overrides: o, picks: map[string]*pick{}}
}

// Satisfies reports whether a concrete version is inside a range, for the
// places that have a version and need to know what it answers to. A spec that
// is a dist-tag rather than a range cannot be checked offline and is taken as
// satisfied.
func Satisfies(version, spec string) (bool, error) {
	v, err := semver.NewVersion(version)
	if err != nil {
		return false, fmt.Errorf("%q is not a version", version)
	}
	spec = strings.TrimSpace(spec)
	if spec == "" {
		return true, nil
	}
	if err := unsupportedSpec("", spec); err != nil {
		return false, err
	}
	c, err := semver.NewConstraint(spec)
	if err != nil {
		return true, nil // a dist-tag: only the registry can answer
	}
	return c.Check(v), nil
}

// Pick resolves one edge: the override if the project set one, else the
// highest version in the range the registry publishes.
func (r *Resolver) Pick(parent, name, spec string) (*Version, Dist, error) {
	if rule, ok := r.Overrides.lookup(parent, name); ok {
		// An override keyed "name@range" applies only where the package would
		// have landed inside that range; the original is resolved to find out.
		if rule.ifSpec == "" {
			spec = rule.use
		} else if v, _, err := r.pickOne(name, spec); err == nil {
			if ok, _ := Satisfies(v.Version, rule.ifSpec); ok {
				spec = rule.use
			}
		}
	}
	p, ok := r.picks[name+"\x00"+spec]
	if !ok {
		rec, dist, err := r.pickOne(name, spec)
		if err != nil {
			return nil, Dist{}, err
		}
		p = &pick{rec: rec, dist: dist}
		r.picks[name+"\x00"+spec] = p
	}
	r.prefetchDeps(p.rec)
	return p.rec, p.dist, nil
}

// prefetchDeps starts the registry reads the walk is about to need: the picked
// version's own dependencies, which drain() visits next. Only "dependencies" is
// warmed — optional dependencies are the platform-specific binaries npm also
// skips (esbuild's dozen @esbuild/* builds under vite, fsevents on Windows), and
// asking for those would cost more than it saves.
func (r *Resolver) prefetchDeps(rec *Version) {
	if r == nil || r.Client == nil || rec == nil || len(rec.Dependencies) == 0 {
		return
	}
	names := make([]string, 0, len(rec.Dependencies))
	for name := range rec.Dependencies {
		names = append(names, name)
	}
	r.Client.Prefetch(names)
}

func (r *Resolver) pickOne(name, spec string) (*Version, Dist, error) {
	spec = strings.TrimSpace(spec)
	if spec == "" {
		spec = "*"
	}
	if err := unsupportedSpec(name, spec); err != nil {
		return nil, Dist{}, err
	}
	pack, err := r.Client.Packument(name)
	if err != nil {
		return nil, Dist{}, err
	}
	var (
		best       *Version
		bestVer    *semver.Version
		constraint *semver.Constraints
	)
	if c, err := semver.NewConstraint(spec); err == nil {
		constraint = c
	} else {
		// Not a range: npm reads such a spec as a dist-tag.
		tag, ok := pack.DistTags[spec]
		if !ok {
			return nil, Dist{}, fmt.Errorf("%s@%s: not a version range, and the registry has no dist-tag %q", name, spec, spec)
		}
		rec, ok := pack.Versions[tag]
		if !ok {
			return nil, Dist{}, fmt.Errorf("%s: dist-tag %s points at %s, which the registry does not publish", name, spec, tag)
		}
		d, err := rec.Info()
		return &rec, d, err
	}
	for version, rec := range pack.Versions {
		v, err := semver.NewVersion(version)
		if err != nil {
			continue
		}
		if !constraint.Check(v) {
			continue
		}
		if bestVer == nil || v.GreaterThan(bestVer) {
			bestVer, best = v, &rec
		}
	}
	if best == nil {
		return nil, Dist{}, &NotFoundError{Name: name + "@" + spec}
	}
	d, err := best.Info()
	if err != nil {
		return nil, Dist{}, fmt.Errorf("%s@%s: %v", name, best.Version, err)
	}
	return best, d, nil
}

// unsupportedSpec refuses the spec forms this installer does not take, by
// name, so a project that needs them is told what is missing rather than given
// a tree that quietly differs from npm's. A directory on disk and the
// "workspace:" protocol never reach here: they are linked, not resolved.
func unsupportedSpec(name, spec string) error {
	for _, prefix := range []string{"git:", "git+", "github:", "gitlab:", "bitbucket:", "http:", "https:", "npm:", "portal:", "patch:", "link:"} {
		if strings.HasPrefix(spec, prefix) {
			why := "this kind of dependency is not installed yet"
			if prefix == "npm:" {
				why = "aliased packages (npm:) are not installed yet"
			}
			return &UnsupportedSpecError{Name: name, Spec: spec, Why: why}
		}
	}
	return nil
}

// Flags carry how a package entered the tree.
type Flags struct {
	Dev      bool
	Optional bool
	Peer     bool
}

// LinkTarget is a package node_modules links to instead of holding: one of the
// project's workspaces, or a directory a "file:" spec names.
type LinkTarget struct {
	Name     string
	Version  string
	Dir      string // slash path from the project root, ".." when it lives outside
	Manifest *Manifest
	// InstallDev says whether the target's devDependencies belong in the tree.
	// They do for a workspace, which is part of the project; they do not for a
	// `file:` dependency, which npm installs as a package and not as source.
	InstallDev bool
}

// Node is one placed package: a directory node_modules will hold.
type Node struct {
	Path     string
	Name     string
	Version  string
	Rec      *Version
	Dist     Dist
	Dev      bool
	Optional bool
	Peer     bool
	// Link marks a node that is a link to a directory rather than a download;
	// Dir is the directory it points at and Manifest that directory's
	// package.json.
	Link     bool
	Dir      string
	Manifest *Manifest
	// Children maps a dependency name to the path of the node that answers it
	// for this package, which is not always the hoisted one.
	Children map[string]string
}

// Tree is a resolved project: the nodes by install path, plus the level index
// the hoister keeps while it places them.
type Tree struct {
	Manifest *Manifest
	Nodes    map[string]*Node
	// Root is the project directory. It is what workspace patterns and "file:"
	// specs are read against, and a project with neither does not need it.
	Root string
	// Workspaces is what the workspaces field named, in lockfile order.
	Workspaces []Workspace
	// Patterns is the workspaces field as written, which the lockfile records.
	Patterns []string

	levels    map[string]map[string]string
	links     map[string]*LinkTarget // by directory
	linkNodes map[string]string      // directory -> the node_modules path that links to it
	wsByName  map[string]*Workspace
	res       *Resolver
	queue     []string
	expanded  map[string]bool
}

// NewTree starts a tree for the manifest, resolving through res.
func NewTree(m *Manifest, res *Resolver) *Tree {
	return &Tree{
		Manifest:  m,
		Nodes:     map[string]*Node{},
		levels:    map[string]map[string]string{"": {}},
		links:     map[string]*LinkTarget{},
		linkNodes: map[string]string{},
		wsByName:  map[string]*Workspace{},
		res:       res,
		expanded:  map[string]bool{},
	}
}

// Build resolves the project's own dependencies and everything under them, the
// workspaces first: they are links node_modules always holds, and a link at the
// root claims its name before any download can.
func (t *Tree) Build() error {
	start := time.Now()
	defer func() {
		// Drain the prefetch pool before the clock stops: the documents it asked
		// for are reads this resolution caused, and leaving them running would
		// both under-report the time and let work outlive the tree.
		if t.res != nil && t.res.Client != nil {
			t.res.Client.Wait()
		}
		report.AddResolve(time.Since(start))
	}()
	if err := t.loadWorkspaces(); err != nil {
		return err
	}
	for _, name := range sortedKeys(t.Manifest.Dependencies) {
		if _, err := t.add("", name, t.Manifest.Dependencies[name], Flags{}); err != nil {
			return err
		}
	}
	for _, name := range sortedKeys(t.Manifest.DevDependencies) {
		if _, ok := t.Manifest.Dependencies[name]; ok {
			continue
		}
		if _, err := t.add("", name, t.Manifest.DevDependencies[name], Flags{Dev: true}); err != nil {
			return err
		}
	}
	for _, name := range sortedKeys(t.Manifest.OptionalDependencies) {
		if _, ok := t.Manifest.Dependencies[name]; ok {
			continue
		}
		if _, err := t.add("", name, t.Manifest.OptionalDependencies[name], Flags{Optional: true}); err != nil {
			return err
		}
	}
	if err := t.drain(); err != nil {
		return err
	}
	return t.peers()
}

// loadWorkspaces expands the workspaces field and links every package it names
// at the root, which is where npm puts them: a workspace is not a dependency of
// anything in particular, so nothing would place it otherwise.
func (t *Tree) loadWorkspaces() error {
	pats, err := t.Manifest.WorkspacePatterns()
	if err != nil {
		return err
	}
	t.Patterns = pats
	if len(pats) == 0 {
		return nil
	}
	if t.Root == "" {
		return errors.New("package.json declares workspaces, and the tree was built without the project directory")
	}
	ws, err := ExpandWorkspaces(t.Root, pats)
	if err != nil {
		return err
	}
	t.Workspaces = ws
	for _, w := range ws {
		if prev, ok := t.wsByName[w.Name]; ok {
			return fmt.Errorf("workspaces %s and %s are both named %s", prev.Dir, w.Dir, w.Name)
		}
		t.wsByName[w.Name] = &w
		t.links[w.Dir] = &LinkTarget{
			Name: w.Name, Version: w.Version, Dir: w.Dir, Manifest: w.Manifest,
			InstallDev: true,
		}
	}
	for _, w := range ws {
		if err := t.linkWorkspace(t.links[w.Dir]); err != nil {
			return err
		}
	}
	return nil
}

// linkWorkspace places one workspace's link at the root level.
func (t *Tree) linkWorkspace(tgt *LinkTarget) error {
	if cur, taken := t.levels[""][tgt.Name]; taken {
		n := t.Nodes[cur]
		if n != nil && n.Link && n.Dir == tgt.Dir {
			return nil
		}
		return fmt.Errorf("workspace %s is named %s, and so is the dependency already at node_modules/%s; npm cannot install both",
			tgt.Dir, tgt.Name, tgt.Name)
	}
	t.addLink("", tgt.Name, tgt, Flags{})
	return nil
}

// drain expands every placed node's dependencies, breadth first, until the
// queue is empty. A link node expands from the directory it points at, and its
// dependencies hoist out of there exactly as a downloaded package's do.
func (t *Tree) drain() error {
	for len(t.queue) > 0 {
		p := t.queue[0]
		t.queue = t.queue[1:]
		if t.expanded[p] {
			continue
		}
		t.expanded[p] = true
		n := t.Nodes[p]
		if n == nil {
			continue
		}
		parent := p
		var deps, opt, dev map[string]string
		if n.Link {
			parent = n.Dir
			deps, opt = n.Manifest.Dependencies, n.Manifest.OptionalDependencies
			if tgt := t.links[n.Dir]; tgt != nil && tgt.InstallDev {
				dev = n.Manifest.DevDependencies
			}
		} else {
			deps, opt = n.Rec.Dependencies, n.Rec.OptionalDependencies
		}
		for _, name := range sortedKeys(deps) {
			if _, err := t.add(parent, name, deps[name], Flags{Dev: n.Dev}); err != nil {
				return err
			}
		}
		for _, name := range sortedKeys(dev) {
			if _, ok := deps[name]; ok {
				continue
			}
			if _, err := t.add(parent, name, dev[name], Flags{Dev: true}); err != nil {
				return err
			}
		}
		for _, name := range sortedKeys(opt) {
			if _, ok := deps[name]; ok {
				continue
			}
			if _, err := t.add(parent, name, opt[name], Flags{Dev: n.Dev, Optional: true}); err != nil {
				return err
			}
		}
	}
	return nil
}

// add places name@spec as a dependency of the package at parent and returns
// the node that answers it. A spec that names a directory — a workspace, or a
// "file:" path — is linked rather than resolved.
func (t *Tree) add(parent, name, spec string, f Flags) (*Node, error) {
	tgt, err := t.linkFor(parent, name, spec)
	if err != nil {
		if f.Optional {
			return nil, nil // an optional dependency that cannot be installed is dropped, as npm drops it
		}
		return nil, err
	}
	if tgt != nil {
		return t.addLink(parent, name, tgt, f), nil
	}
	rec, dist, err := t.res.Pick(t.parentName(parent), name, spec)
	if err != nil {
		if f.Optional {
			return nil, nil // an optional dependency that cannot resolve is dropped, as npm drops it
		}
		return nil, err
	}
	p := t.place(parent, name, rec.Version)
	if n, ok := t.Nodes[p]; ok {
		n.Dev = n.Dev || f.Dev
		n.Optional = n.Optional || f.Optional
		n.Peer = n.Peer || f.Peer
		t.edge(parent, name, p)
		return n, nil
	}
	n := &Node{
		Path: p, Name: name, Version: rec.Version, Rec: rec, Dist: dist,
		Dev: f.Dev, Optional: f.Optional, Peer: f.Peer,
		Children: map[string]string{},
	}
	t.Nodes[p] = n
	t.queue = append(t.queue, p)
	t.edge(parent, name, p)
	return n, nil
}

// addLink places a link to a directory as the answer to name, and queues the
// directory so its own dependencies are resolved into the tree.
func (t *Tree) addLink(parent, name string, tgt *LinkTarget, f Flags) *Node {
	p := t.place(parent, name, tgt.Version)
	if n, ok := t.Nodes[p]; ok {
		n.Dev = n.Dev || f.Dev
		n.Optional = n.Optional || f.Optional
		n.Peer = n.Peer || f.Peer
		t.edge(parent, name, p)
		return n
	}
	n := &Node{
		Path: p, Name: name, Version: tgt.Version, Link: true,
		Dir: tgt.Dir, Manifest: tgt.Manifest,
		Dev: f.Dev, Optional: f.Optional, Peer: f.Peer,
		Children: map[string]string{},
	}
	t.Nodes[p] = n
	t.linkNodes[tgt.Dir] = p
	t.queue = append(t.queue, p)
	t.edge(parent, name, p)
	return n
}

// linkFor says whether this dependency is a directory to link, and which.
//
// A workspace answers to its own name when the range accepts the version it
// holds; a range that does not is a request for a published version, and npm
// fetches one, so that is what happens here too. The "workspace:" protocol and
// a "file:" path name a directory outright.
func (t *Tree) linkFor(parent, name, spec string) (*LinkTarget, error) {
	if rel, ok := localSpecPath(spec); ok {
		return t.localTarget(t.dirOf(parent), name, spec, rel)
	}
	ws, ok := t.wsByName[name]
	if !ok {
		if strings.HasPrefix(spec, "workspace:") {
			return nil, &UnsupportedSpecError{Name: name, Spec: spec, Why: "no workspace in this project has that name"}
		}
		return nil, nil
	}
	if strings.HasPrefix(spec, "workspace:") {
		want := strings.TrimPrefix(spec, "workspace:")
		if !workspaceAccepts(want, ws.Version) {
			return nil, fmt.Errorf("%s@%s: workspace %s holds version %s", name, spec, ws.Dir, ws.Version)
		}
		return t.links[ws.Dir], nil
	}
	if ok, err := Satisfies(ws.Version, spec); err != nil || !ok {
		return nil, nil
	}
	return t.links[ws.Dir], nil
}

// workspaceAccepts reads the range the "workspace:" protocol carries: "*", "^"
// and "~" all mean "whatever the workspace holds", and anything else is a range
// the version has to satisfy.
func workspaceAccepts(want, version string) bool {
	switch strings.TrimSpace(want) {
	case "", "*", "^", "~":
		return true
	}
	ok, err := Satisfies(version, want)
	return err == nil && ok
}

// localTarget reads the package.json of the directory a "file:" spec names, or
// a local path written plainly, and returns the link to it. The path is read
// relative to the package that declared it, which is what npm does.
func (t *Tree) localTarget(from, name, spec, rel string) (*LinkTarget, error) {
	if t.Root == "" {
		return nil, &UnsupportedSpecError{Name: name, Spec: spec, Why: "a directory can only be linked into a project whose root is known"}
	}
	dir := path.Clean(path.Join(from, filepath.ToSlash(rel)))
	abs := filepath.Join(t.Root, filepath.FromSlash(dir))
	if filepath.IsAbs(rel) {
		abs = rel
		if d, err := filepath.Rel(t.Root, rel); err == nil {
			dir = filepath.ToSlash(d)
		} else {
			dir = filepath.ToSlash(rel)
		}
	}
	if tgt, ok := t.links[dir]; ok {
		return tgt, nil
	}
	m, err := ReadManifest(filepath.Join(abs, "package.json"))
	if err != nil {
		return nil, fmt.Errorf("%s@%s names %s, which holds no package.json", name, spec, dir)
	}
	v := m.Version
	if v == "" {
		v = "0.0.0"
	}
	tgt := &LinkTarget{Name: name, Version: v, Dir: dir, Manifest: m}
	t.links[dir] = tgt
	return tgt, nil
}

// dirOf is the directory a dependent's own package.json sits in: a downloaded
// package's node_modules path, or a link's target.
func (t *Tree) dirOf(parent string) string {
	if parent == "" {
		return ""
	}
	if n := t.Nodes[parent]; n != nil && n.Link {
		return n.Dir
	}
	return parent
}

// edge records which node answers a dependency of parent, so a graph with a
// copy nested inside a package still names the copy it uses. A workspace's
// dependencies are resolved from its directory, and the node that stands for
// that directory is the link node_modules holds.
func (t *Tree) edge(parent, name, p string) {
	if parent == "" {
		return
	}
	if n := t.Nodes[parent]; n != nil {
		n.Children[name] = p
		return
	}
	if nodePath, ok := t.linkNodes[parent]; ok {
		if n := t.Nodes[nodePath]; n != nil {
			n.Children[name] = p
		}
	}
}

// parentName is the package a node path belongs to, for override keys. A link
// directory is its own package, and the node that links to it is elsewhere.
func (t *Tree) parentName(p string) string {
	if p == "" {
		return t.Manifest.Name
	}
	if n := t.Nodes[p]; n != nil {
		return n.Name
	}
	if tgt := t.links[p]; tgt != nil && tgt.Manifest != nil && tgt.Manifest.Name != "" {
		return tgt.Manifest.Name
	}
	return pkgDirName(p)
}

// place picks the directory name@version goes in: the shallowest level from the
// root down to the dependent whose node_modules does not already hold a
// different version of the name.
func (t *Tree) place(parent, name, version string) string {
	for _, lvl := range levelsOf(parent) {
		cur, taken := t.levels[lvl][name]
		if taken {
			if t.Nodes[cur].Version == version {
				return cur
			}
			continue // another version sits here, so this level and above are out
		}
		p := path.Join(lvl, "node_modules", name)
		if t.levels[lvl] == nil {
			t.levels[lvl] = map[string]string{}
		}
		t.levels[lvl][name] = p
		return p
	}
	// Every level up to the dependent already holds another version, so the copy
	// has to live in the dependent's own node_modules — or, if another version
	// was hoisted into it, inside that copy.
	lvl := parent
	for {
		if cur, taken := t.levels[lvl][name]; taken {
			if t.Nodes[cur].Version == version {
				return cur
			}
			lvl = cur
			continue
		}
		break
	}
	p := path.Join(lvl, "node_modules", name)
	if t.levels[lvl] == nil {
		t.levels[lvl] = map[string]string{}
	}
	t.levels[lvl][name] = p
	return p
}

// levelsOf lists the node_modules levels a dependency of parent may land in,
// shallowest first, ending with parent's own.
func levelsOf(parent string) []string {
	out := []string{""}
	if parent == "" {
		return out
	}
	parts := strings.Split(parent, "/node_modules/")
	cur := parts[0]
	out = append(out, cur)
	for _, part := range parts[1:] {
		cur += "/node_modules/" + part
		out = append(out, cur)
	}
	return out
}

// peers makes every peer requirement real, in npm 7+'s shape:
//
//   - satisfied by whatever node's lookup would find at or above the package,
//     in which case nothing is installed;
//   - the nearest such copy decides. A package with its own incompatible copy
//     beside it does not become satisfied by a compatible one higher up, because
//     at runtime it would load the copy it holds;
//   - when the nearest copy does not satisfy the range, a satisfying version is
//     installed in the dependent's own node_modules, which is how two packages
//     wanting different majors of one peer both get what they asked for;
//   - an optional peer that is absent is not installed at all, and one that is
//     present but unsatisfying gets a copy of its own.
func (t *Tree) peers() error {
	const rounds = 10
	for round := 0; round < rounds; round++ {
		added := false
		for _, p := range t.Paths() {
			n := t.Nodes[p]
			if n.Link {
				continue // a linked directory's peers are its own package.json's, read on expand
			}
			for _, name := range sortedKeys(n.Rec.PeerDependencies) {
				spec := n.Rec.PeerDependencies[name]
				optional := false
				if meta, ok := n.Rec.PeerDependenciesMeta[name]; ok {
					optional = meta.Optional
				}
				if done, found := t.peerState(p, name, spec); done || (optional && !found) {
					continue
				}
				before := len(t.Nodes)
				if _, err := t.add(p, name, spec, Flags{Dev: n.Dev, Peer: true, Optional: optional}); err != nil {
					return err
				}
				if len(t.Nodes) > before {
					added = true
				}
			}
		}
		if err := t.drain(); err != nil {
			return err
		}
		if !added {
			return nil
		}
	}
	return nil
}

// peerState reports what node's lookup from p already finds for name: whether a
// version that satisfies spec would be loaded (done), and whether the name is
// there at all (found). Only the nearest copy counts — the deepest level that
// holds the name is the one a require() inside p resolves to.
func (t *Tree) peerState(p, name, spec string) (done, found bool) {
	lvls := levelsOf(p)
	for i := len(lvls) - 1; i >= 0; i-- {
		cur, ok := t.levels[lvls[i]][name]
		if !ok {
			continue
		}
		n := t.Nodes[cur]
		if n == nil {
			return false, true
		}
		ok, err := Satisfies(n.Version, spec)
		return err == nil && ok, true
	}
	return false, false
}

// Paths returns the installed paths, shallowest first.
func (t *Tree) Paths() []string {
	out := make([]string, 0, len(t.Nodes))
	for p := range t.Nodes {
		out = append(out, p)
	}
	sort.Slice(out, func(i, j int) bool {
		di, dj := strings.Count(out[i], "/"), strings.Count(out[j], "/")
		if di != dj {
			return di < dj
		}
		return out[i] < out[j]
	})
	return out
}

// Lock turns a node into its lockfile entry. A link records the directory it
// points at and nothing else, which is npm's entry: the package it names is the
// entry at that directory, and its version lives there.
func (n *Node) Lock() *LockPackage {
	if n.Link {
		return &LockPackage{Resolved: n.Dir, Link: true}
	}
	return &LockPackage{
		Name:                 n.Name,
		Version:              n.Version,
		Resolved:             n.Dist.Tarball,
		Integrity:            n.Dist.Integrity,
		Dev:                  n.Dev,
		Optional:             n.Optional,
		DevOptional:          n.Dev && n.Optional,
		Peer:                 n.Peer,
		Bin:                  n.Rec.Bin,
		Engines:              n.Rec.Engines,
		OS:                   n.Rec.OS,
		CPU:                  n.Rec.CPU,
		Libc:                 n.Rec.Libc,
		Dependencies:         n.Rec.Dependencies,
		OptionalDependencies: n.Rec.OptionalDependencies,
		PeerDependencies:     n.Rec.PeerDependencies,
		PeerDependenciesMeta: n.Rec.PeerDependenciesMeta,
	}
}
