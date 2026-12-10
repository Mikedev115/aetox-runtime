package npmfetch

// The content store. `fetch` keeps one flat store/node_modules/<name> tree, one
// version per name, which is what the runtime's flags and esbuild resolve
// against. `install` needs more than that: a real dependency graph holds two
// versions of one name, and every tree that wants a version should be able to
// link the same download rather than have its own copy. So a second layout sits
// beside it — packages/<name>/<version>/ — holding the extracted tarball as the
// registry shipped it, and install hardlinks a node_modules tree out of it.

import (
	"crypto/sha256"
	"crypto/sha512"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/pkg/report"
)

// Fetcher fills the content store, and counts what it cost so a run can report
// it. A tree already in place is not refetched. It is safe to use from several
// goroutines at once, which is how install keeps the wire busy: each package is
// its own directory and its own download.
type Fetcher struct {
	Store *Store

	mu       sync.Mutex
	requests int // tarball GETs issued
	bytes    int64
}

// Stats reports the downloads and bytes this fetcher cost.
func (f *Fetcher) Stats() (requests int, bytes int64) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.requests, f.bytes
}

func (f *Fetcher) count(n int) {
	f.mu.Lock()
	f.requests++
	f.bytes += int64(n)
	f.mu.Unlock()
}

// PackageDir is where the content store keeps name@version.
func (s *Store) PackageDir(name, version string) string {
	return filepath.Join(s.Root, "packages", filepath.FromSlash(name), version)
}

// pkgMeta is what the store remembers about one extracted package. It lives
// beside the tree, not inside it: a linked node_modules must hold exactly the
// files the tarball did.
type pkgMeta struct {
	Name      string `json:"name"`
	Version   string `json:"version"`
	Integrity string `json:"integrity"`
	SHA256    string `json:"sha256"`
	Files     int    `json:"files"`
	Fetched   string `json:"fetched"`
}

// Ensure makes name@version's extracted tree available and returns its
// directory and whether it was already there. integrity is the "sha512-..."
// value a lockfile carries; an empty one means the caller has none and the
// registry's tarball is taken as it comes (the version it claims is still
// checked against the one asked for).
func (f *Fetcher) Ensure(name, version, integrity string) (string, bool, error) {
	if !pkgName.MatchString(name) {
		return "", false, fmt.Errorf("%q is not an npm package name", name)
	}
	if !pkgVersion.MatchString(version) {
		return "", false, fmt.Errorf("%s: %q is not an npm version", name, version)
	}
	want := ""
	if integrity != "" {
		if !strings.HasPrefix(integrity, "sha512-") {
			return "", false, fmt.Errorf("%s@%s: integrity %q is not sha512-<base64>", name, version, integrity)
		}
		want = strings.TrimPrefix(integrity, "sha512-")
	}
	dest := f.Store.PackageDir(name, version)
	metaPath := dest + ".json"
	if !f.Store.Refresh {
		if m, err := readMeta(metaPath); err == nil && m.Version == version &&
			(want == "" || m.Integrity == "sha512-"+want) {
			if _, err := os.Stat(filepath.Join(dest, "package.json")); err == nil {
				return dest, true, nil
			}
		}
	}
	sum, files, err := f.install(name, version, want, dest)
	if err != nil {
		return "", false, err
	}
	m := pkgMeta{
		Name: name, Version: version, SHA256: sum, Files: files,
		Fetched: time.Now().UTC().Format(time.RFC3339),
	}
	if want != "" {
		m.Integrity = "sha512-" + want
	}
	if b, err := json.MarshalIndent(m, "", "  "); err == nil {
		if err := os.MkdirAll(filepath.Dir(metaPath), 0o755); err == nil {
			_ = writeAtomic(metaPath, append(b, '\n'), 0o644)
		}
	}
	return dest, false, nil
}

func readMeta(p string) (pkgMeta, error) {
	var m pkgMeta
	b, err := os.ReadFile(p)
	if err != nil {
		return m, err
	}
	return m, json.Unmarshal(b, &m)
}

// install downloads one package, verifies it, and publishes it at dest. It
// returns the tarball's sha256 and how many files it holds.
func (f *Fetcher) install(name, version, wantSHA512, dest string) (string, int, error) {
	url := tarballURL(f.Store.Registry, name, version)
	data, err := f.Store.download(url)
	if err != nil {
		return "", 0, err
	}
	f.count(len(data))
	sum := sha512.Sum512(data)
	got := base64.StdEncoding.EncodeToString(sum[:])
	if wantSHA512 != "" && got != wantSHA512 {
		return "", 0, fmt.Errorf("integrity mismatch for %s@%s from %s: want sha512-%s, got sha512-%s",
			name, version, url, wantSHA512, got)
	}
	digest := sha256.Sum256(data)

	if err := os.MkdirAll(filepath.Join(f.Store.Root, ".tmp"), 0o755); err != nil {
		return "", 0, err
	}
	tmp, err := os.MkdirTemp(filepath.Join(f.Store.Root, ".tmp"), sanitize(name)+"-")
	if err != nil {
		return "", 0, err
	}
	defer os.RemoveAll(tmp)
	extractStart := time.Now()
	if err := extractTgz(data, tmp); err != nil {
		return "", 0, err
	}
	report.AddExtract(time.Since(extractStart))
	claimed, err := packageVersion(tmp)
	if err != nil {
		return "", 0, fmt.Errorf("%s: %v", name, err)
	}
	if claimed != version {
		return "", 0, fmt.Errorf("tarball of %s holds %s, wanted %s", name, claimed, version)
	}
	n, err := countFiles(tmp)
	if err != nil {
		return "", 0, err
	}
	if err := os.MkdirAll(filepath.Dir(dest), 0o755); err != nil {
		return "", 0, err
	}
	if err := moveIntoPlace(tmp, dest); err != nil {
		return "", 0, fmt.Errorf("move %s into place: %v", name, err)
	}
	return hex.EncodeToString(digest[:]), n, nil
}

// countFiles reports how many regular files a tree holds.
func countFiles(dir string) (int, error) {
	n := 0
	err := filepath.WalkDir(dir, func(_ string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if !d.IsDir() {
			n++
		}
		return nil
	})
	return n, err
}
