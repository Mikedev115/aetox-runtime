package pkg

// The lockfile. install writes its own and reads npm's, and the two are the
// same document: package-lock v3's "packages" map, keyed by install path, one
// entry per directory node_modules will hold. Choosing npm's shape rather than
// inventing one means a project can be installed by either tool from either
// file, `npm ci` can read what we wrote, and one reader serves both — the
// difference between the two files is only the name and who resolves.

import (
	"encoding/json"
	"fmt"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"
)

const (
	// LockFileName is the lockfile install writes.
	LockFileName = "aetox-packages.lock.json"

	// NpmLockFileName is the one npm writes, which --frozen reads when a
	// project has no lock of ours: an npm user should not have to run npm to
	// install without it.
	NpmLockFileName = "package-lock.json"

	// LockfileVersion is npm's v3: a flat "packages" map and nothing hidden in
	// a second representation. v2 is accepted on read, since it carries the
	// same map.
	LockfileVersion = 3
)

// Lockfile is one project's resolved tree.
type Lockfile struct {
	Name            string                  `json:"name,omitempty"`
	Version         string                  `json:"version,omitempty"`
	LockfileVersion int                     `json:"lockfileVersion"`
	Requires        bool                    `json:"requires"`
	Packages        map[string]*LockPackage `json:"packages"`
}

// LockPackage is one directory node_modules will hold: "" is the project
// itself, "node_modules/vite" a dependency, "node_modules/a/node_modules/b" a
// copy that had to be kept apart from the hoisted one.
type LockPackage struct {
	Name                 string              `json:"name,omitempty"`
	Version              string              `json:"version,omitempty"`
	Resolved             string              `json:"resolved,omitempty"`
	Integrity            string              `json:"integrity,omitempty"`
	Link                 bool                `json:"link,omitempty"`
	Dev                  bool                `json:"dev,omitempty"`
	Optional             bool                `json:"optional,omitempty"`
	DevOptional          bool                `json:"devOptional,omitempty"`
	Peer                 bool                `json:"peer,omitempty"`
	HasInstallScript     bool                `json:"hasInstallScript,omitempty"`
	Bin                  json.RawMessage     `json:"bin,omitempty"`
	Engines              map[string]string   `json:"engines,omitempty"`
	OS                   []string            `json:"os,omitempty"`
	CPU                  []string            `json:"cpu,omitempty"`
	Libc                 []string            `json:"libc,omitempty"`
	Dependencies         map[string]string   `json:"dependencies,omitempty"`
	DevDependencies      map[string]string   `json:"devDependencies,omitempty"`
	OptionalDependencies map[string]string   `json:"optionalDependencies,omitempty"`
	PeerDependencies     map[string]string   `json:"peerDependencies,omitempty"`
	PeerDependenciesMeta map[string]PeerMeta `json:"peerDependenciesMeta,omitempty"`
	// Workspaces is the root entry's workspaces field, as written.
	Workspaces []string `json:"workspaces,omitempty"`
}

// ReadLockfile reads one lockfile, ours or npm's. Nothing in it is trusted to
// describe a path outside node_modules: a lockfile is data from wherever the
// project came from.
func ReadLockfile(p string) (*Lockfile, error) {
	b, err := os.ReadFile(p)
	if err != nil {
		return nil, fmt.Errorf("read %s: %v", p, err)
	}
	var lf Lockfile
	if err := json.Unmarshal(b, &lf); err != nil {
		return nil, fmt.Errorf("%s is not a package-lock v3 document: %v", p, err)
	}
	if lf.LockfileVersion < 2 || lf.LockfileVersion > LockfileVersion {
		if lf.LockfileVersion == 1 {
			return nil, fmt.Errorf("%s is lockfile v1, which records no install tree; regenerate it with `npm install --package-lock-only`", p)
		}
		return nil, fmt.Errorf("%s is lockfile v%d, want v%d", p, lf.LockfileVersion, LockfileVersion)
	}
	if len(lf.Packages) == 0 {
		return nil, fmt.Errorf("%s has no packages map", p)
	}
	if lf.Packages[""] == nil {
		return nil, fmt.Errorf("%s has no root entry", p)
	}
	// A link entry names a directory the project already holds; that directory
	// is the only path a lockfile may key outside a node_modules.
	linked := map[string]bool{}
	for p, pkg := range lf.Packages {
		if !pkg.Link {
			continue
		}
		if !installPath(p) {
			return nil, fmt.Errorf("%s: a link entry must sit in a node_modules, not at %q", p, p)
		}
		if pkg.Resolved == "" {
			return nil, fmt.Errorf("%s: a link entry with no directory to point at", p)
		}
		linked[cleanLinkTarget(pkg.Resolved)] = true
	}
	for p, pkg := range lf.Packages {
		if !validLockPath(p) {
			return nil, fmt.Errorf("%s: %q is not a path this installer writes", p, p)
		}
		if p == "" {
			continue
		}
		if pkg.Link {
			continue // checked above; the target directory is where its version lives
		}
		if !installPath(p) && !linked[p] {
			return nil, fmt.Errorf("%s: %q is outside node_modules and is no link's target", p, p)
		}
		if pkg.Version == "" {
			return nil, fmt.Errorf("%s: %s has no version", p, p)
		}
		if !pkgVersionRE.MatchString(pkg.Version) {
			return nil, fmt.Errorf("%s: %s has version %q, which is not a version", p, p, pkg.Version)
		}
		if pkg.Integrity != "" && !strings.HasPrefix(pkg.Integrity, "sha512-") {
			return nil, fmt.Errorf("%s: %s has integrity %q, want sha512-<base64>", p, p, pkg.Integrity)
		}
	}
	return &lf, nil
}

// WriteLockfile writes p the way npm writes a lockfile: two-space JSON, keys
// sorted by encoding/json, one trailing newline, replaced atomically.
func WriteLockfile(p string, lf *Lockfile) error {
	b, err := json.MarshalIndent(lf, "", "  ")
	if err != nil {
		return err
	}
	b = append(b, '\n')
	return writeFileAtomic(p, b, 0o644)
}

// Paths returns every install path in lockfile order: shortest first, so a
// parent is created before the copy nested inside it.
func (lf *Lockfile) Paths() []string {
	out := make([]string, 0, len(lf.Packages))
	for p := range lf.Packages {
		if p == "" {
			continue
		}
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

// validLockPath accepts the root, a directory under some node_modules, and a
// workspace directory, with no component that could climb out of the project.
// Which of those a path is allowed to be is decided by ReadLockfile.
func validLockPath(p string) bool {
	if p == "" {
		return true
	}
	if strings.HasPrefix(p, "/") || strings.HasPrefix(p, `\`) || strings.ContainsAny(p, `:\`) {
		return false
	}
	for _, seg := range strings.Split(p, "/") {
		if seg == "" || seg == "." || seg == ".." {
			return false
		}
	}
	return true
}

// installPath reports whether a lockfile key is a directory the installer
// creates: one that sits inside a node_modules.
func installPath(p string) bool {
	return p == "" || strings.HasPrefix(p, "node_modules/") || strings.Contains(p, "/node_modules/")
}

// cleanLinkTarget is a link entry's target as the path it resolves to, with
// npm's "file:" scheme and any trailing slash taken off.
func cleanLinkTarget(resolved string) string {
	t := strings.TrimPrefix(resolved, "file:")
	t = path.Clean(filepath.ToSlash(t))
	return t
}

// CheckSync reports whether this lockfile installs what the manifest asks for.
// That is the whole promise of --frozen: the tree installed is the one that was
// written down, with no resolution run and no version chosen at install time.
//
// The workspaces the project now names are passed in with it: a workspace added
// since the lockfile was written is a tree the lockfile does not describe, and
// so is one removed.
func (lf *Lockfile) CheckSync(m *Manifest, ws ...Workspace) error {
	root := lf.Packages[""]
	if root == nil {
		return fmt.Errorf("%s has no root entry", LockFileName)
	}
	var missing, wrong []string
	check := func(deps map[string]string, dir string) {
		for _, name := range sortedKeys(deps) {
			spec := deps[name]
			node := lf.answer(dir, name)
			if node == nil {
				missing = append(missing, name+"@"+spec)
				continue
			}
			if node.Link {
				// A link answers with the version at the directory it names; a
				// directory spec has no range for that version to satisfy.
				if _, local := localSpecPath(spec); local || strings.HasPrefix(spec, "workspace:") {
					continue
				}
				target := lf.Packages[cleanLinkTarget(node.Resolved)]
				if target == nil || target.Version == "" {
					missing = append(missing, name+"@"+spec+" (a link with no version behind it)")
					continue
				}
				if ok, err := Satisfies(target.Version, spec); err == nil && !ok {
					wrong = append(wrong, fmt.Sprintf("%s@%s does not satisfy %s", name, target.Version, spec))
				}
				continue
			}
			if node.Version == "" {
				missing = append(missing, name+"@"+spec)
				continue
			}
			ok, err := Satisfies(node.Version, spec)
			if err != nil {
				missing = append(missing, name+"@"+spec+" ("+err.Error()+")")
				continue
			}
			if !ok {
				wrong = append(wrong, fmt.Sprintf("%s@%s does not satisfy %s", name, node.Version, spec))
			}
		}
	}
	check(m.Dependencies, "")
	check(m.DevDependencies, "")
	check(m.OptionalDependencies, "")
	for _, w := range ws {
		check(w.Manifest.Dependencies, w.Dir)
		check(w.Manifest.DevDependencies, w.Dir)
		check(w.Manifest.OptionalDependencies, w.Dir)
		link := lf.Packages["node_modules/"+w.Name]
		if link == nil || !link.Link || cleanLinkTarget(link.Resolved) != path.Clean(w.Dir) {
			missing = append(missing, fmt.Sprintf("workspace %s@%s at %s", w.Name, w.Version, w.Dir))
		}
	}
	var problems []string
	if len(missing) > 0 {
		problems = append(problems, "not in the lockfile: "+strings.Join(missing, ", "))
	}
	if len(wrong) > 0 {
		problems = append(problems, "out of range: "+strings.Join(wrong, ", "))
	}
	if len(problems) > 0 {
		return fmt.Errorf("package.json and the lockfile are not in sync: %s", strings.Join(problems, "; "))
	}
	return nil
}

// answer is the lockfile entry that answers a dependency of the package at dir:
// the copy nested in that package's own node_modules when there is one, else
// the hoisted one at the root. It is the lookup node itself will do.
func (lf *Lockfile) answer(dir, name string) *LockPackage {
	if dir != "" {
		if p := lf.Packages[dir+"/node_modules/"+name]; p != nil {
			return p
		}
	}
	return lf.Packages["node_modules/"+name]
}

// FromTree turns a resolved tree into a lockfile, in the order npm records:
// the project first, then each placed directory by path.
func FromTree(t *Tree) *Lockfile {
	lf := &Lockfile{
		Name:            t.Manifest.Name,
		Version:         t.Manifest.Version,
		LockfileVersion: LockfileVersion,
		Requires:        true,
		Packages:        map[string]*LockPackage{},
	}
	lf.Packages[""] = &LockPackage{
		Name:                 t.Manifest.Name,
		Version:              t.Manifest.Version,
		Dependencies:         nonEmpty(t.Manifest.Dependencies),
		DevDependencies:      nonEmpty(t.Manifest.DevDependencies),
		OptionalDependencies: nonEmpty(t.Manifest.OptionalDependencies),
		Workspaces:           t.Patterns,
	}
	for _, w := range t.Workspaces {
		lf.Packages[w.Dir] = &LockPackage{
			Name:                 w.Name,
			Version:              w.Version,
			Dependencies:         nonEmpty(w.Manifest.Dependencies),
			DevDependencies:      nonEmpty(w.Manifest.DevDependencies),
			OptionalDependencies: nonEmpty(w.Manifest.OptionalDependencies),
			PeerDependencies:     nonEmpty(w.Manifest.PeerDependencies),
		}
	}
	for _, p := range t.Paths() {
		n := t.Nodes[p]
		lf.Packages[p] = n.Lock()
		if !n.Link || n.Manifest == nil {
			continue
		}
		// A linked directory is a package the lockfile describes in its own
		// right, at the path it sits at — unless it lives outside the project,
		// where no relative key can name it.
		if strings.HasPrefix(n.Dir, "..") {
			continue
		}
		if _, ok := lf.Packages[n.Dir]; ok {
			continue
		}
		entry := &LockPackage{
			Name:                 n.Manifest.Name,
			Version:              n.Version,
			Dependencies:         nonEmpty(n.Manifest.Dependencies),
			OptionalDependencies: nonEmpty(n.Manifest.OptionalDependencies),
			PeerDependencies:     nonEmpty(n.Manifest.PeerDependencies),
		}
		if tgt := t.links[n.Dir]; tgt != nil && tgt.InstallDev {
			entry.DevDependencies = nonEmpty(n.Manifest.DevDependencies)
		}
		lf.Packages[n.Dir] = entry
	}
	return lf
}

func nonEmpty(m map[string]string) map[string]string {
	if len(m) == 0 {
		return nil
	}
	out := make(map[string]string, len(m))
	for k, v := range m {
		out[k] = v
	}
	return out
}

func sortedKeys(m map[string]string) []string {
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

// binPath is a package's bin name and the script it runs, from npm's three
// spellings of the field: one script (named after the package), or a map.
func (p *LockPackage) binPath(pkgName string) map[string]string {
	out := map[string]string{}
	if len(p.Bin) == 0 {
		return out
	}
	var one string
	if err := json.Unmarshal(p.Bin, &one); err == nil {
		out[shortName(pkgName)] = one
		return out
	}
	var many map[string]string
	if err := json.Unmarshal(p.Bin, &many); err == nil {
		for k, v := range many {
			out[k] = v
		}
	}
	return out
}

// shortName is a package's name without its scope, the name npm gives a bin
// declared as a single string.
func shortName(name string) string {
	if i := strings.LastIndex(name, "/"); i >= 0 {
		return name[i+1:]
	}
	return name
}

// pkgDirName is the package a lockfile path holds: everything after the last
// node_modules segment. It is not path.Base, because a scoped name carries a
// slash of its own — "node_modules/@adobe/css-tools" is @adobe/css-tools, not
// css-tools.
func pkgDirName(p string) string {
	const sep = "/node_modules/"
	if i := strings.LastIndex(p, sep); i >= 0 {
		return p[i+len(sep):]
	}
	return strings.TrimPrefix(p, "node_modules/")
}
