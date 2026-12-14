// Package npmfetch fills the package store from a lockfile: download the
// tarball, verify its sha512, extract it under .aetox-rt/store/node_modules,
// and record it in the index. No npm, no node_modules tree to maintain.
package npmfetch

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/pkg/httpx"
	"github.com/aetox/aetox-runtime/internal/pkg/report"
)

// DefaultRegistry is the npm registry the lockfile's integrity values come from.
const DefaultRegistry = "https://registry.npmjs.org"

// maxTarball caps one download so a wrong URL cannot fill the disk.
const maxTarball = 256 << 20

// pkgName and pkgVersion keep a lockfile from steering the download or the
// extraction anywhere: no "..", no absolute path, no scheme in a name.
var (
	pkgName    = regexp.MustCompile(`^(@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$`)
	pkgVersion = regexp.MustCompile(`^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$`)
)

// LockEntry is one line of aetox.lock.json.
type LockEntry struct {
	Name      string `json:"name"`
	Version   string `json:"version"`
	Integrity string `json:"integrity"`
}

// IndexEntry is what the store remembers about one extracted package.
type IndexEntry struct {
	Version string `json:"version"`
	SHA256  string `json:"sha256"`
	Path    string `json:"path"`
}

// Index is .aetox-rt/store/index.json.
type Index map[string]IndexEntry

// Line is one {"ev":"fetch"} line on stdout.
type Line struct {
	V       int    `json:"v"`
	Ev      string `json:"ev"`
	Name    string `json:"name"`
	Version string `json:"version"`
	OK      bool   `json:"ok"`
	Cached  bool   `json:"cached,omitempty"`
	Error   string `json:"error,omitempty"`
}

// Store is one package store rooted at <cwd>/.aetox-rt/store.
type Store struct {
	Root     string // <cwd>/.aetox-rt/store
	Registry string
	Refresh  bool
	HTTP     *http.Client
}

// OpenStore returns the store under cwd.
func OpenStore(cwd string) *Store {
	reg := os.Getenv("AETOX_NPM_REGISTRY")
	if reg == "" {
		reg = DefaultRegistry
	}
	return &Store{
		Root:     filepath.Join(cwd, ".aetox-rt", "store"),
		Registry: strings.TrimSuffix(reg, "/"),
		HTTP:     &http.Client{Timeout: 120 * time.Second, Transport: httpx.Transport()},
	}
}

// ReadLock parses a lockfile.
func ReadLock(p string) ([]LockEntry, error) {
	b, err := os.ReadFile(p)
	if err != nil {
		return nil, fmt.Errorf("read %s: %v", p, err)
	}
	var entries []LockEntry
	if err := json.Unmarshal(b, &entries); err != nil {
		return nil, fmt.Errorf("%s is not a JSON array of {name,version,integrity}: %v", p, err)
	}
	for i, e := range entries {
		if !pkgName.MatchString(e.Name) {
			return nil, fmt.Errorf("%s entry %d: %q is not an npm package name", p, i, e.Name)
		}
		if !pkgVersion.MatchString(e.Version) {
			return nil, fmt.Errorf("%s entry %d: %q is not an npm version", p, i, e.Version)
		}
		if e.Integrity == "" {
			return nil, fmt.Errorf("%s entry %d needs name, version and integrity", p, i)
		}
		if !strings.HasPrefix(e.Integrity, "sha512-") {
			return nil, fmt.Errorf("%s: %s has integrity %q, want sha512-<base64>", p, e.Name, e.Integrity)
		}
	}
	return entries, nil
}

// Fetch installs every lock entry. One Line is produced per package; the
// returned error is non-nil when any package failed.
func (s *Store) Fetch(entries []LockEntry) ([]Line, error) {
	idx, err := s.loadIndex()
	if err != nil {
		return nil, err
	}
	lines := make([]Line, 0, len(entries))
	var failed []string
	for _, e := range entries {
		line := Line{V: 0, Ev: "fetch", Name: e.Name, Version: e.Version}
		dest := filepath.Join(s.Root, "node_modules", filepath.FromSlash(e.Name))
		if !s.Refresh {
			if cur, ok := idx[e.Name]; ok && cur.Version == e.Version {
				if _, statErr := os.Stat(dest); statErr == nil {
					line.OK, line.Cached = true, true
					lines = append(lines, line)
					continue
				}
			}
		}
		sum, gotVersion, err := s.install(e, dest)
		if err != nil {
			line.OK, line.Error = false, err.Error()
			failed = append(failed, e.Name+": "+err.Error())
			lines = append(lines, line)
			continue
		}
		if gotVersion != e.Version {
			err := fmt.Errorf("tarball holds %s@%s, lockfile says %s", e.Name, gotVersion, e.Version)
			line.OK, line.Error = false, err.Error()
			failed = append(failed, e.Name+": "+err.Error())
			lines = append(lines, line)
			continue
		}
		// Path is relative to the working directory, so it reads as the
		// .aetox-rt/store/node_modules/<name> a consumer will actually open.
		rel, err := filepath.Rel(filepath.Dir(filepath.Dir(s.Root)), dest)
		if err != nil {
			return lines, err
		}
		idx[e.Name] = IndexEntry{Version: gotVersion, SHA256: sum, Path: filepath.ToSlash(rel)}
		line.OK = true
		lines = append(lines, line)
	}
	if err := s.saveIndex(idx); err != nil {
		return lines, err
	}
	if len(failed) > 0 {
		return lines, errors.New(strings.Join(failed, "; "))
	}
	return lines, nil
}

// index returns the path of index.json.
func (s *Store) indexPath() string { return filepath.Join(s.Root, "index.json") }

func (s *Store) loadIndex() (Index, error) {
	idx := Index{}
	b, err := os.ReadFile(s.indexPath())
	if err != nil {
		if os.IsNotExist(err) {
			return idx, nil
		}
		return nil, err
	}
	if len(bytes.TrimSpace(b)) == 0 {
		return idx, nil
	}
	if err := json.Unmarshal(b, &idx); err != nil {
		return nil, fmt.Errorf("%s is corrupt: %v", s.indexPath(), err)
	}
	return idx, nil
}

func (s *Store) saveIndex(idx Index) error {
	b, err := json.MarshalIndent(idx, "", "  ")
	if err != nil {
		return err
	}
	b = append(b, '\n')
	if err := os.MkdirAll(s.Root, 0o755); err != nil {
		return err
	}
	return writeAtomic(s.indexPath(), b, 0o644)
}

// install downloads one package, verifies it, and moves it into dest. It
// returns the tarball's sha256 and the version its own package.json claims.
func (s *Store) install(e LockEntry, dest string) (string, string, error) {
	url := tarballURL(s.Registry, e.Name, e.Version)
	data, err := s.download(url)
	if err != nil {
		return "", "", err
	}
	want := strings.TrimPrefix(e.Integrity, "sha512-")
	sum := sha512.Sum512(data)
	got := base64.StdEncoding.EncodeToString(sum[:])
	if got != want {
		return "", "", fmt.Errorf("integrity mismatch for %s@%s from %s: want sha512-%s, got sha512-%s",
			e.Name, e.Version, url, want, got)
	}
	digest := sha256.Sum256(data)

	if err := os.MkdirAll(filepath.Join(s.Root, ".tmp"), 0o755); err != nil {
		return "", "", err
	}
	tmp, err := os.MkdirTemp(filepath.Join(s.Root, ".tmp"), sanitize(e.Name)+"-")
	if err != nil {
		return "", "", err
	}
	defer os.RemoveAll(tmp)

	if err := extractPackage(data, tmp); err != nil {
		return "", "", err
	}
	version, err := packageVersion(tmp)
	if err != nil {
		return "", "", fmt.Errorf("%s: %v", e.Name, err)
	}
	if err := os.MkdirAll(filepath.Dir(dest), 0o755); err != nil {
		return "", "", err
	}
	if err := moveIntoPlace(tmp, dest); err != nil {
		return "", "", fmt.Errorf("move %s into place: %v", e.Name, err)
	}
	return hex.EncodeToString(digest[:]), version, nil
}

// packageVersion reads the version the extracted package claims.
func packageVersion(dir string) (string, error) {
	b, err := os.ReadFile(filepath.Join(dir, "package.json"))
	if err != nil {
		return "", fmt.Errorf("no package.json in the tarball: %v", err)
	}
	var pkg struct {
		Version string `json:"version"`
	}
	if err := json.Unmarshal(b, &pkg); err != nil {
		return "", fmt.Errorf("package.json is not JSON: %v", err)
	}
	if pkg.Version == "" {
		return "", errors.New("package.json has no version")
	}
	return pkg.Version, nil
}

func (s *Store) download(url string) ([]byte, error) {
	start := time.Now()
	req, err := http.NewRequest(http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", "aetox-rt/0.2.0")
	req.Header.Set("Accept", "application/octet-stream")
	resp, err := s.HTTP.Do(req)
	if err != nil {
		return nil, fmt.Errorf("GET %s: %v", url, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("GET %s: HTTP %d", url, resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxTarball+1))
	if err != nil {
		return nil, fmt.Errorf("GET %s: %v", url, err)
	}
	if len(body) > maxTarball {
		return nil, fmt.Errorf("GET %s: larger than %d MB", url, maxTarball>>20)
	}
	report.AddFetch(time.Since(start), len(body))
	return body, nil
}

// tarballURL builds registry.npmjs.org/<name>/-/<basename>-<version>.tgz,
// where a scoped name drops its scope in the file name.
func tarballURL(registry, name, version string) string {
	short := name
	if i := strings.LastIndex(name, "/"); i >= 0 {
		short = name[i+1:]
	}
	return registry + "/" + name + "/-/" + short + "-" + version + ".tgz"
}

// inflateTarball returns a tarball's raw tar bytes.
//
// It decompresses into one buffer sized up front from the gzip trailer's ISIZE
// field — the uncompressed size of the member, which is exact for anything under
// 4 GB — so the buffer never has to grow and copy what it already holds. Bun
// does the same (bun.com/blog/behind-the-scenes-of-bun-install: "Last 4 bytes of
// a gzip-compressed file are the uncompressed size"), and denoland/deno #32511
// took the same hint for Deno's extractor. A hint outside 16 bytes..64 MB is
// ignored rather than trusted, which is Bun's bound too: a corrupt trailer must
// not ask for a 4 GB allocation.
//
// Decompressing to a buffer, rather than reading entries straight out of the
// gzip stream, is what lets each file be written from the bytes already in
// memory instead of through a second read of the stream (denoland/deno #32541).
func inflateTarball(data []byte) ([]byte, error) {
	out := bytes.NewBuffer(make([]byte, 0, isize(data)))
	zr, err := gzip.NewReader(bytes.NewReader(data))
	if err != nil {
		return nil, fmt.Errorf("tarball is not gzip: %v", err)
	}
	defer zr.Close()
	if _, err := out.ReadFrom(zr); err != nil {
		return nil, fmt.Errorf("inflate tarball: %v", err)
	}
	return out.Bytes(), nil
}

// isize reads the uncompressed size out of a gzip file's trailer, or 0 when the
// number is not something worth preallocating.
func isize(data []byte) int {
	const min, max = 16, 64 << 20
	if len(data) < 18 {
		return 0
	}
	n := binary.LittleEndian.Uint32(data[len(data)-4:])
	if n < min || n > max {
		return 0
	}
	return int(n)
}

// extractPackage unpacks one package tarball, with the system tar when there is
// one and extractTgz when there is not, and times whichever ran so
// extract_wall_ms keeps measuring the same step.
func extractPackage(data []byte, dest string) error {
	start := time.Now()
	ok, err := extractWithTar(data, dest)
	if err == nil && !ok {
		err = extractTgz(data, dest)
	}
	if err != nil {
		return err
	}
	report.AddExtract(time.Since(start))
	return nil
}

// extractTgz unpacks a package tarball, stripping the tarball's root directory.
//
// The root is the first segment of the first usable entry — npm writes
// "package/", DefinitelyTyped's @types tarballs wrap the same files in a
// directory named after the package — so it is learned during the one pass
// rather than by decompressing the tarball twice to ask first. (It used to be
// asked first: `tarballRoot` inflated the whole tarball to read one name, and
// then extractTgz inflated it again. Two inflates of every tarball, for a name.
// denoland/deno #32408 split the same work in Deno's extractor into one
// decompress and one write phase.)
//
// Directories are made once each: a tarball lists every file with its parent
// path, so asking the filesystem to make the same directory for each of a
// package's hundred files costs a hundred syscalls that already answered
// (denoland/deno #32541).
func extractTgz(data []byte, dest string) error {
	tarData, err := inflateTarball(data)
	if err != nil {
		return err
	}
	root := ""
	created := make(map[string]bool, 32)
	var scratch []byte
	tr := tar.NewReader(bytes.NewReader(tarData))
	for {
		hdr, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return fmt.Errorf("read tarball: %v", err)
		}
		name := path.Clean(strings.TrimPrefix(hdr.Name, "./"))
		first := strings.SplitN(strings.TrimPrefix(name, "/"), "/", 2)[0]
		if root == "" {
			if first == "" || first == "." || first == ".." {
				continue
			}
			root = first
		}
		if name == root {
			continue
		}
		if !strings.HasPrefix(name, root+"/") {
			continue
		}
		// path.Clean against a root keeps ../ from escaping dest.
		rel := strings.TrimPrefix(path.Clean("/"+strings.TrimPrefix(name, root+"/")), "/")
		if rel == "" || rel == "." {
			continue
		}
		target := filepath.Join(dest, filepath.FromSlash(rel))
		if !strings.HasPrefix(target, dest+string(os.PathSeparator)) {
			continue // a tarball entry that would land outside its package
		}
		switch hdr.Typeflag {
		case tar.TypeDir:
			if created[target] {
				continue
			}
			created[target] = true
			if err := os.MkdirAll(target, 0o755); err != nil {
				return err
			}
		case tar.TypeReg:
			dir := filepath.Dir(target)
			if !created[dir] {
				created[dir] = true
				if err := os.MkdirAll(dir, 0o755); err != nil {
					return err
				}
			}
			// The size is the header's claim, and the header is the tarball's:
			// no entry can hold more bytes than the archive it came in.
			if hdr.Size < 0 || hdr.Size > int64(len(tarData)) {
				return fmt.Errorf("tarball entry %s claims %d bytes, larger than the %d-byte archive", rel, hdr.Size, len(tarData))
			}
			mode := hdr.FileInfo().Mode().Perm()
			if mode == 0 {
				mode = 0o644
			}
			// One scratch buffer, resized only when a file is larger than any
			// before it: the bytes are already in tarData, so this is a copy into
			// a buffer that exists, not a growing allocation per file.
			if int64(cap(scratch)) < hdr.Size {
				scratch = make([]byte, hdr.Size)
			}
			body := scratch[:hdr.Size]
			if _, err := io.ReadFull(tr, body); err != nil {
				return fmt.Errorf("read tarball entry %s: %v", rel, err)
			}
			if err := os.WriteFile(target, body, mode); err != nil {
				return err
			}
		default:
			// Links and devices are not part of a package's files; skip them
			// rather than let a tarball place a path outside the store.
		}
	}
	if root == "" {
		return errors.New("tarball is empty")
	}
	return nil
}

// moveIntoPlace publishes the extracted tree at dest. A rename is atomic and
// is what the store wants, but not every filesystem allows renaming a
// directory: on WSL's /mnt/d (9p, drvfs) rename(2) returns EACCES for a
// directory even when mv(1) does it by hand, so there the tree is copied into
// place instead. dest is only ever touched after the tarball's sha512 and
// version have been checked, so a torn publish cannot come from a bad tarball.
func moveIntoPlace(tmp, dest string) error {
	if err := os.RemoveAll(dest); err != nil {
		return err
	}
	if err := os.Rename(tmp, dest); err == nil {
		return nil
	}
	if err := copyTree(tmp, dest); err != nil {
		os.RemoveAll(dest) // never leave half a package in the store
		return err
	}
	return nil
}

// copyTree copies src into dst, keeping each file's permission bits.
func copyTree(src, dst string) error {
	return filepath.WalkDir(src, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(src, p)
		if err != nil {
			return err
		}
		target := filepath.Join(dst, rel)
		if d.IsDir() {
			return os.MkdirAll(target, 0o755)
		}
		if !d.Type().IsRegular() {
			return nil // links and devices are not part of a package's files
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		mode := info.Mode().Perm()
		if mode == 0 {
			mode = 0o644
		}
		return copyFile(p, target, mode)
	})
}

// copyFile streams one file, so a package's largest file never has to fit in
// memory beside the tarball it came from.
func copyFile(src, dst string, mode os.FileMode) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, mode)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

func sanitize(name string) string {
	r := strings.NewReplacer("/", "_", "@", "", "..", "_")
	return r.Replace(name)
}

// writeAtomic writes p via a temp file in the same directory and a rename.
func writeAtomic(p string, b []byte, mode os.FileMode) error {
	dir := filepath.Dir(p)
	f, err := os.CreateTemp(dir, "."+filepath.Base(p)+".*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	if _, err := f.Write(b); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Chmod(mode); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Close(); err != nil {
		os.Remove(tmp)
		return err
	}
	if err := os.Rename(tmp, p); err != nil {
		os.Remove(tmp)
		return err
	}
	return nil
}
