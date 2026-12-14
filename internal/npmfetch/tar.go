package npmfetch

// Extraction handed to the system tar.
//
// extractTgz below writes a package's files one os.WriteFile at a time. That is
// the wrong instrument for a tree of fourteen thousand small files: measured on
// this box with verify/bench/writebench, a Go loop writing 14,979 real files
// costs 4.9–6.2 ms per file and `tar.exe -xf` on the same tree costs
// 0.37–0.51 ms — 16× faster — with the volume ruled out (C: within 1–9% of D:).
// Extraction is ~92 s of a 107 s cold install, so the cost is the write method
// and neither the disk nor the tree.
//
// The tarball's bytes are checked against the lockfile's sha512 before either
// extractor runs (store.go, fetch.go), so tar is handed exactly the bytes this
// process already verified, on stdin, and never a file it opened itself. What
// tar produces is walked before it is published: every path must land under
// dest, and anything that is not a regular file or a directory is removed —
// a symlink is the one thing a tarball can leave behind that a later write
// would follow out of the store.

import (
	"bytes"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
)

// The tar found on PATH, and the optional flags it accepts, discovered once
// for the process rather than per package: a cold install runs one tar per
// tarball and there are some two thousand of them.
var (
	tarOnce sync.Once
	tarBin  string   // path to tar, "" when there is none on PATH
	tarArgs []string // the optional flags that tar takes, from its own --help
)

// tarStrip is every argument extraction needs, in bsdtar's required order: the
// mode specifier first, then the archive (stdin). Where it lands is the
// process's working directory (runTar sets it), not a -C argument: a path in
// argv is one an MSYS or Cygwin tar on Windows reads as a POSIX path and cannot
// open, while a working directory reaches every tar the same way.
//
// -z is named rather than left to detection: bsdtar sniffs gzip on a pipe, but
// GNU tar only sniffs a seekable file and refuses stdin with "Archive is
// compressed. Use -z option" — which on every GNU tar made this path fail and
// fall back to extractTgz without a word.
//
// --strip-components=1 replaces the root directory extractTgz learns from its
// first usable entry: it drops the leading component of every name, which is
// "package/" for npm's own tarballs and the package name for DefinitelyTyped's.
func tarStrip() []string {
	return []string{"-x", "-z", "-f", "-", "--strip-components=1"}
}

// tarCommand returns the tar to use and the optional flags it accepts, asking
// once. A flags list already narrowed by a failed attempt is kept.
func tarCommand() (string, []string) {
	tarOnce.Do(func() {
		p, err := exec.LookPath("tar")
		if err != nil || p == "" {
			return
		}
		tarBin = p
		out, _ := exec.Command(p, "--help").CombinedOutput()
		tarArgs = tarOptionalFlags(string(out))
	})
	return tarBin, tarArgs
}

// tarOptionalFlags reads `tar --help` for the two flags that keep an archive's
// uid/gid and permission bits from being restored into the store.
//
// GNU tar lists both in its help. bsdtar's help is a summary and names neither,
// yet the binary takes both (checked against bsdtar 3.8.9 / libarchive 3.8.9,
// which is what Windows ships), so a tar that calls itself bsdtar or libarchive
// is given them. A tar that takes neither still extracts correctly; the flags
// only stop a stranger's tarball from setting an owner or a mode in the store.
func tarOptionalFlags(help string) []string {
	bsdtar := strings.Contains(help, "bsdtar") || strings.Contains(help, "libarchive")
	var out []string
	for _, f := range []string{"--no-same-owner", "--no-same-permissions"} {
		if strings.Contains(help, f) || bsdtar {
			out = append(out, f)
		}
	}
	return out
}

// extractWithTar unpacks a package tarball with the system tar.
//
// ok is false when there is no tar on PATH, or when this tar could not do the
// job: the caller then falls back to extractTgz, because extraction must never
// be the step that decides an install fails on an unfamiliar platform. An error
// means tar ran and the tree it produced is not one a package may contain.
func extractWithTar(data []byte, dest string) (ok bool, err error) {
	name, flags := tarCommand()
	if name == "" {
		return false, nil
	}
	if err := os.MkdirAll(dest, 0o755); err != nil {
		return false, nil
	}
	if runErr := runTar(name, data, dest, flags); runErr != nil {
		// The optional flags came from --help; a tar that still refuses one is
		// given none of them once, and the simpler set is kept for the rest of
		// the run.
		if len(flags) == 0 || runTar(name, data, dest, nil) != nil {
			return false, nil
		}
		tarArgs = nil
	}
	if err := verifyTarTree(dest); err != nil {
		os.RemoveAll(dest) // a tree that is not a package is not left behind
		return true, err
	}
	return true, nil
}

// runTar feeds one tarball to tar on stdin and lets it write into dest.
func runTar(name string, data []byte, dest string, flags []string) error {
	args := append(tarStrip(), flags...)
	cmd := exec.Command(name, args...)
	cmd.Dir = dest
	cmd.Stdin = bytes.NewReader(data)
	cmd.Stdout = io.Discard
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("%s: %v: %s", name, err, strings.TrimSpace(stderr.String()))
	}
	return nil
}

// verifyTarTree checks what tar produced before anything is published from it.
//
// tar is a program reading an archive a stranger wrote, so the result is not
// taken on trust. Every path is required to resolve under dest (a name that
// climbed out would not be listed here at all, and tar's own refusal of ".."
// and leading "/" is what keeps that from happening); every entry that is not a
// regular file or a directory — a symlink, a device, a fifo — is deleted, which
// is what extractTgz does by skipping them; and a tree with no entries left is
// an error, since an empty package is not a package.
func verifyTarTree(dest string) error {
	st, err := os.Lstat(dest)
	if err != nil {
		return err
	}
	if !st.IsDir() {
		return fmt.Errorf("%s is not a directory", dest)
	}
	var odd []string
	kept := 0
	err = filepath.WalkDir(dest, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, relErr := filepath.Rel(dest, p)
		if relErr != nil {
			return fmt.Errorf("%s is not under %s: %v", p, dest, relErr)
		}
		if rel == ".." || strings.HasPrefix(rel, ".."+string(os.PathSeparator)) || filepath.IsAbs(rel) {
			return fmt.Errorf("%s escapes %s", p, dest)
		}
		if rel == "." {
			return nil
		}
		if d.IsDir() || d.Type().IsRegular() {
			kept++
			return nil
		}
		odd = append(odd, p)
		return nil
	})
	if err != nil {
		return err
	}
	for _, p := range odd {
		if err := os.RemoveAll(p); err != nil {
			return fmt.Errorf("remove %s: %v", p, err)
		}
	}
	if kept == 0 {
		return fmt.Errorf("%s holds no files", dest)
	}
	return nil
}
