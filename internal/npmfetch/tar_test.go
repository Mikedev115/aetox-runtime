package npmfetch

// The system-tar extractor has to be indistinguishable from the Go one on a
// well-formed tarball, and stricter on a hostile one.

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"sync"
	"testing"
)

// entry is one member of a tarball a test builds in memory.
type entry struct {
	name string
	mode int64
	flag byte // 0 means a regular file
	body string
	link string
}

// makeTgz builds a .tgz from entries, the way a registry would ship it.
func makeTgz(t *testing.T, entries ...entry) []byte {
	t.Helper()
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	for _, e := range entries {
		flag := e.flag
		if flag == 0 {
			flag = tar.TypeReg
		}
		h := &tar.Header{Name: e.name, Mode: e.mode, Typeflag: flag, Linkname: e.link}
		if flag == tar.TypeReg {
			h.Size = int64(len(e.body))
		}
		if err := tw.WriteHeader(h); err != nil {
			t.Fatalf("header %s: %v", e.name, err)
		}
		if flag == tar.TypeReg {
			if _, err := tw.Write([]byte(e.body)); err != nil {
				t.Fatalf("body %s: %v", e.name, err)
			}
		}
	}
	if err := tw.Close(); err != nil {
		t.Fatalf("close tar: %v", err)
	}
	if err := gz.Close(); err != nil {
		t.Fatalf("close gzip: %v", err)
	}
	return buf.Bytes()
}

// resetTar forgets the tar discovered for the process, so a test can ask again
// under a different PATH. Tests in this package do not run in parallel.
func resetTar(t *testing.T) {
	t.Helper()
	t.Cleanup(func() {
		tarOnce = sync.Once{}
		tarBin = ""
		tarArgs = nil
	})
	tarOnce = sync.Once{}
	tarBin = ""
	tarArgs = nil
}

// modeKey is the part of a file's mode the two extractors can be expected to
// agree on: Windows has no execute bit, so only writable against read-only is
// comparable there.
func modeKey(fi os.FileInfo) string {
	if runtime.GOOS == "windows" {
		if fi.Mode().Perm()&0o200 != 0 {
			return "rw"
		}
		return "ro"
	}
	return fi.Mode().Perm().String()
}

// treeListing describes a tree as rel path -> mode and content.
func treeListing(t *testing.T, root string) map[string]string {
	t.Helper()
	out := map[string]string{}
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if p == root {
			return nil
		}
		rel, err := filepath.Rel(root, p)
		if err != nil {
			return err
		}
		rel = filepath.ToSlash(rel)
		if d.IsDir() {
			out[rel+"/"] = "dir"
			return nil
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		b, err := os.ReadFile(p)
		if err != nil {
			return err
		}
		out[rel] = modeKey(info) + ":" + string(b)
		return nil
	})
	if err != nil {
		t.Fatalf("walk %s: %v", root, err)
	}
	return out
}

// hasSymlink reports the first symlink under root, or "".
func hasSymlink(t *testing.T, root string) string {
	t.Helper()
	found := ""
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.Type()&fs.ModeSymlink != 0 && found == "" {
			found = p
		}
		return nil
	})
	if err != nil {
		t.Fatalf("walk %s: %v", root, err)
	}
	return found
}

// A root directory, a nested directory and an executable file: tar has to
// produce the tree extractTgz produces, file for file and mode for mode.
func TestExtractWithTarMatchesExtractTgz(t *testing.T) {
	if name, _ := tarCommand(); name == "" {
		t.Skip("no tar on PATH; extractTgz is the only extractor here")
	}
	data := makeTgz(t,
		entry{name: "package/", mode: 0o755, flag: tar.TypeDir},
		entry{name: "package/package.json", mode: 0o644, body: `{"name":"x","version":"1.0.0"}`},
		entry{name: "package/lib/a.js", mode: 0o644, body: "module.exports=1"},
		entry{name: "package/bin/cli.js", mode: 0o755, body: "#!/usr/bin/env node\n"},
	)
	dir := t.TempDir()
	withTar, withGo := filepath.Join(dir, "tar"), filepath.Join(dir, "go")
	if err := os.MkdirAll(withTar, 0o755); err != nil {
		t.Fatal(err)
	}
	ok, err := extractWithTar(data, withTar)
	if err != nil {
		t.Fatalf("extractWithTar: %v", err)
	}
	if !ok {
		t.Fatalf("extractWithTar used no tar even though one is on PATH")
	}
	if err := extractTgz(data, withGo); err != nil {
		t.Fatalf("extractTgz: %v", err)
	}
	got, want := treeListing(t, withTar), treeListing(t, withGo)
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("tar tree differs from extractTgz:\ntar: %v\ngo:  %v", got, want)
	}
	for _, rel := range []string{"package.json", "lib/a.js", "bin/cli.js"} {
		if _, there := got[rel]; !there {
			t.Fatalf("tar tree is missing %s: %v", rel, got)
		}
	}
}

// An entry that climbs out is not written outside dest. tar strips the ".."
// with one leading component and refuses the deeper one; either way the parent
// must stay clean.
func TestExtractWithTarKeepsEscapeInsideDest(t *testing.T) {
	if name, _ := tarCommand(); name == "" {
		t.Skip("no tar on PATH; extractTgz is the only extractor here")
	}
	data := makeTgz(t,
		entry{name: "package/", mode: 0o755, flag: tar.TypeDir},
		entry{name: "package/package.json", mode: 0o644, body: `{"version":"1.0.0"}`},
		entry{name: "../escape.txt", mode: 0o644, body: "escaped"},
		entry{name: "package/../../evil.txt", mode: 0o644, body: "escaped twice"},
	)
	parent := t.TempDir()
	dest := filepath.Join(parent, "out")
	if err := os.MkdirAll(dest, 0o755); err != nil {
		t.Fatal(err)
	}
	// Neither outcome is an error to the caller: tar may refuse the archive,
	// in which case ok is false and extractTgz runs instead.
	if _, err := extractWithTar(data, dest); err != nil {
		t.Fatalf("extractWithTar: %v", err)
	}
	for _, p := range []string{
		filepath.Join(parent, "escape.txt"),
		filepath.Join(parent, "evil.txt"),
		filepath.Join(filepath.Dir(parent), "escape.txt"),
		filepath.Join(filepath.Dir(parent), "evil.txt"),
	} {
		if _, err := os.Lstat(p); err == nil {
			t.Fatalf("%s was written outside dest", p)
		}
	}
}

// A symlink is the one entry a later write would follow out of the store, so
// the tree that ends up in the store must not hold one — whichever extractor
// ran. On Windows a tar without SeCreateSymbolicLinkPrivilege refuses the whole
// archive, which hands it to extractTgz; that path has to keep the same
// promise, so both are checked here.
func TestExtractWithTarLeavesNoSymlink(t *testing.T) {
	if name, _ := tarCommand(); name == "" {
		t.Skip("no tar on PATH; extractTgz is the only extractor here")
	}
	data := makeTgz(t,
		entry{name: "package/", mode: 0o755, flag: tar.TypeDir},
		entry{name: "package/package.json", mode: 0o644, body: `{"version":"1.0.0"}`},
		entry{name: "package/link", mode: 0o777, flag: tar.TypeSymlink, link: "../../outside.txt"},
	)
	dest := filepath.Join(t.TempDir(), "out")
	if err := os.MkdirAll(dest, 0o755); err != nil {
		t.Fatal(err)
	}
	ok, err := extractWithTar(data, dest)
	if err != nil {
		t.Fatalf("extractWithTar: %v", err)
	}
	if !ok {
		// tar refused the archive; the install path must still land a tree
		// whose link entry is gone rather than present.
		dest = filepath.Join(t.TempDir(), "fallback")
		if err := extractPackage(data, dest); err != nil {
			t.Fatalf("extractPackage over the fallback: %v", err)
		}
	}
	if p := hasSymlink(t, dest); p != "" {
		t.Fatalf("%s is still a symlink after extraction", p)
	}
	if _, err := os.Stat(filepath.Join(dest, "package.json")); err != nil {
		t.Fatalf("the regular file beside the symlink is gone: %v", err)
	}
}

// A tarball with no entries is not a package.
func TestExtractWithTarEmptyArchiveIsAnError(t *testing.T) {
	if name, _ := tarCommand(); name == "" {
		t.Skip("no tar on PATH; extractTgz is the only extractor here")
	}
	dest := filepath.Join(t.TempDir(), "out")
	if err := os.MkdirAll(dest, 0o755); err != nil {
		t.Fatal(err)
	}
	// GNU tar extracts an empty archive and verifyTarTree refuses the tree;
	// bsdtar (Windows, macOS) refuses the archive itself, which reads as
	// ok=false and hands it to extractTgz. Either way it must not succeed.
	ok, err := extractWithTar(makeTgz(t), dest)
	if ok && err == nil {
		t.Fatal("an empty tarball extracted without error")
	}
	if err := extractPackage(makeTgz(t), filepath.Join(t.TempDir(), "pkg")); err == nil {
		t.Fatal("extractPackage accepted an empty tarball")
	}
}

// With no tar on PATH the package still installs: extractPackage falls through
// to extractTgz and the tree is the same one.
func TestExtractPackageFallsBackWithoutTar(t *testing.T) {
	resetTar(t)
	t.Setenv("PATH", t.TempDir())
	if name, _ := tarCommand(); name != "" {
		t.Fatalf("found tar at %q with an empty PATH", name)
	}
	data := makeTgz(t,
		entry{name: "package/", mode: 0o755, flag: tar.TypeDir},
		entry{name: "package/package.json", mode: 0o644, body: `{"version":"1.0.0"}`},
		entry{name: "package/lib/a.js", mode: 0o644, body: "module.exports=1"},
	)
	dest := filepath.Join(t.TempDir(), "out")
	if err := extractPackage(data, dest); err != nil {
		t.Fatalf("extractPackage without tar: %v", err)
	}
	b, err := os.ReadFile(filepath.Join(dest, "lib", "a.js"))
	if err != nil {
		t.Fatalf("fallback tree is missing lib/a.js: %v", err)
	}
	if strings.TrimSpace(string(b)) != "module.exports=1" {
		t.Fatalf("lib/a.js holds %q", b)
	}
}

// makeLink leaves a link at path pointing outside the tree: a symlink when
// this process may make one, a directory junction on Windows when it may not
// (a junction is a reparse point too, and a write through it lands outside just
// the same). It skips when neither is possible.
func makeLink(t *testing.T, path, target string) {
	t.Helper()
	if err := os.Symlink(target, path); err == nil {
		return
	}
	if runtime.GOOS != "windows" {
		t.Skipf("cannot make a symlink here")
	}
	if err := os.MkdirAll(target, 0o755); err != nil {
		t.Fatal(err)
	}
	abs, err := filepath.Abs(target)
	if err != nil {
		t.Fatal(err)
	}
	if out, err := exec.Command("cmd", "/c", "mklink", "/J", path, abs).CombinedOutput(); err != nil {
		t.Skipf("cannot make a link here: %v: %s", err, out)
	}
}

// verifyTarTree is the last line of defence, so it is tested on a tree it did
// not get from tar: a link goes, files and directories stay.
func TestVerifyTarTreeRemovesWhatIsNotAPackageFile(t *testing.T) {
	dest := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dest, "lib"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dest, "lib", "a.js"), []byte("a"), 0o644); err != nil {
		t.Fatal(err)
	}
	target := filepath.Join(t.TempDir(), "outside")
	makeLink(t, filepath.Join(dest, "link"), target)
	if err := verifyTarTree(dest); err != nil {
		t.Fatalf("verifyTarTree: %v", err)
	}
	if p := hasSymlink(t, dest); p != "" {
		t.Fatalf("%s survived verification", p)
	}
	if _, err := os.Stat(filepath.Join(dest, "lib", "a.js")); err != nil {
		t.Fatalf("a regular file was removed: %v", err)
	}
	empty := t.TempDir()
	if err := verifyTarTree(empty); err == nil {
		t.Fatal("a tree with no entries passed verification")
	}
}

// A header is the tarball's own claim about how big an entry is. One that
// claims more bytes than the whole archive holds must be refused, not
// allocated: a 64 GB buffer for a 1 KB tarball takes the process down before
// the short read could be reported.
func TestExtractTgzRefusesEntryLargerThanArchive(t *testing.T) {
	var raw bytes.Buffer
	tw := tar.NewWriter(&raw)
	if err := tw.WriteHeader(&tar.Header{Name: "package/index.js", Mode: 0o644, Size: 1, Typeflag: tar.TypeReg, Format: tar.FormatGNU}); err != nil {
		t.Fatal(err)
	}
	if _, err := tw.Write([]byte("x")); err != nil {
		t.Fatal(err)
	}
	tw.Close()
	b := raw.Bytes()
	// Rewrite the size field (offset 124, 12 bytes) as GNU base-256: 64 GiB.
	size := b[124:136]
	for i := range size {
		size[i] = 0
	}
	size[0] = 0x80
	size[7] = 0x10 // 0x10 << 32 = 64 GiB
	// Recompute the header checksum (offset 148, 8 bytes).
	for i := 148; i < 156; i++ {
		b[i] = ' '
	}
	sum := 0
	for _, c := range b[:512] {
		sum += int(c)
	}
	copy(b[148:156], []byte(fmt.Sprintf("%06o\x00 ", sum)))
	var gzBuf bytes.Buffer
	gz := gzip.NewWriter(&gzBuf)
	gz.Write(b)
	gz.Close()

	err := extractTgz(gzBuf.Bytes(), t.TempDir())
	if err == nil || !strings.Contains(err.Error(), "larger than") {
		t.Fatalf("want an entry-larger-than-archive error, got %v", err)
	}
}
