package pkg

// Workspaces: the packages a project's own directory tree already holds.
//
// npm installs them as links rather than copies — node_modules/a is a junction
// to packages/a — because the project is edited there and a copy would be a
// second version of the same directory. Their dependencies are hoisted exactly
// like the root's, so a workspace's dependency and the root's share one copy
// when the versions agree.
//
// The same machinery carries a `file:` dependency: a directory on disk is
// linked in, its own dependencies resolved into the tree, and the lockfile
// records the link and the directory it names.

import (
	"encoding/json"
	"fmt"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"
)

// Workspace is one directory the workspaces field names, read from its own
// package.json.
type Workspace struct {
	Name     string
	Version  string
	Dir      string // slash path from the project root, e.g. "packages/a"
	Manifest *Manifest
}

// WorkspacePatterns returns the paths the workspaces field names, in the two
// spellings npm accepts: a list, or {"packages": [...]}.
func (m *Manifest) WorkspacePatterns() ([]string, error) {
	raw := strings.TrimSpace(string(m.Workspaces))
	if raw == "" || raw == "null" {
		return nil, nil
	}
	var list []string
	if err := json.Unmarshal(m.Workspaces, &list); err == nil {
		return list, nil
	}
	var obj struct {
		Packages []string `json:"packages"`
	}
	if err := json.Unmarshal(m.Workspaces, &obj); err != nil {
		return nil, fmt.Errorf("package.json workspaces: want a list or {\"packages\": [...]}, got %s", raw)
	}
	return obj.Packages, nil
}

// ExpandWorkspaces turns the workspace patterns into the packages they name.
// A pattern is a path relative to the project, matched with the shell's wild-
// cards plus "**" for any depth, and a "!" at the front removes what an earlier
// pattern matched — npm reads the field the same way.
func ExpandWorkspaces(root string, patterns []string) ([]Workspace, error) {
	keep := map[string]bool{}
	for _, raw := range patterns {
		p := strings.TrimSpace(raw)
		if p == "" {
			continue
		}
		neg := strings.HasPrefix(p, "!")
		if neg {
			p = strings.TrimPrefix(p, "!")
		}
		dirs, err := matchWorkspaceDirs(root, p)
		if err != nil {
			return nil, fmt.Errorf("workspaces %q: %v", raw, err)
		}
		for _, d := range dirs {
			keep[d] = !neg
		}
	}
	dirs := make([]string, 0, len(keep))
	for d, ok := range keep {
		if ok {
			dirs = append(dirs, d)
		}
	}
	sort.Strings(dirs)
	out := make([]Workspace, 0, len(dirs))
	for _, d := range dirs {
		m, err := ReadManifest(filepath.Join(root, filepath.FromSlash(d), "package.json"))
		if err != nil {
			return nil, err
		}
		if m.Name == "" {
			return nil, fmt.Errorf("workspace %s has no name; node_modules cannot link it", d)
		}
		v := m.Version
		if v == "" {
			v = "0.0.0"
		}
		out = append(out, Workspace{Name: m.Name, Version: v, Dir: d, Manifest: m})
	}
	return out, nil
}

// matchWorkspaceDirs lists the directories under root that a pattern names and
// that hold a package.json.
func matchWorkspaceDirs(root, pattern string) ([]string, error) {
	pat := filepath.ToSlash(strings.TrimSpace(pattern))
	pat = strings.TrimPrefix(pat, "./")
	pat = strings.TrimSuffix(pat, "/")
	if pat == "" || pat == "." {
		return nil, nil
	}
	segs := strings.Split(pat, "/")
	var out []string
	var walk func(rel string, i, depth int) error
	walk = func(rel string, i, depth int) error {
		if depth > 16 {
			return nil // a "**" pattern that names no floor would walk forever
		}
		if i == len(segs) {
			if rel == "" {
				return nil
			}
			if _, err := os.Stat(filepath.Join(root, filepath.FromSlash(rel), "package.json")); err == nil {
				out = append(out, rel)
			}
			return nil
		}
		if segs[i] == "**" {
			// "**" is any number of directories, including none.
			if err := walk(rel, i+1, depth); err != nil {
				return err
			}
			for _, name := range subdirs(root, rel) {
				if err := walk(path.Join(rel, name), i, depth+1); err != nil {
					return err
				}
			}
			return nil
		}
		for _, name := range subdirs(root, rel) {
			if ok, _ := path.Match(segs[i], name); ok {
				if err := walk(path.Join(rel, name), i+1, depth+1); err != nil {
					return err
				}
			}
		}
		return nil
	}
	if err := walk("", 0, 0); err != nil {
		return nil, err
	}
	sort.Strings(out)
	return out, nil
}

// subdirs lists the directories directly under root/rel that a workspace
// pattern may descend into: node_modules and dot directories are not part of
// the project's own layout.
func subdirs(root, rel string) []string {
	entries, err := os.ReadDir(filepath.Join(root, filepath.FromSlash(rel)))
	if err != nil {
		return nil
	}
	out := make([]string, 0, len(entries))
	for _, e := range entries {
		if !e.IsDir() || e.Name() == "node_modules" || strings.HasPrefix(e.Name(), ".") {
			continue
		}
		out = append(out, e.Name())
	}
	sort.Strings(out)
	return out
}

// localSpecPath reports whether a dependency spec names a directory on disk,
// and returns that path as written. npm accepts the "file:" scheme and, as a
// shorthand, a path starting with "." or "/".
func localSpecPath(spec string) (string, bool) {
	s := strings.TrimSpace(spec)
	if strings.HasPrefix(s, "file:") {
		return strings.TrimPrefix(s, "file:"), true
	}
	switch {
	case s == "." || s == "..":
		return s, true
	case strings.HasPrefix(s, "./"), strings.HasPrefix(s, "../"),
		strings.HasPrefix(s, `.\`), strings.HasPrefix(s, `..\`),
		strings.HasPrefix(s, "/"), filepath.IsAbs(s):
		return s, true
	}
	return "", false
}
