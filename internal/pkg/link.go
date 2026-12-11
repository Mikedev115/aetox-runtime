package pkg

// Linking: turning a lockfile into node_modules.
//
// Every file is a hardlink to the content store's copy of the tarball it came
// from, so two projects that want vite share one download and one set of bytes;
// a filesystem that cannot hardlink — another volume, some container mounts —
// falls back to a copy, and the run reports how many took which road.
//
// The tree is cleared first, as npm ci clears it: what install leaves behind is
// the lockfile, in full, and nothing that was there before.

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/pkg/report"
)

// Fetcher is the content store as link uses it: hand me name@version's
// extracted tree. npmfetch.Fetcher is the implementation that downloads.
type Fetcher interface {
	Ensure(name, version, integrity string) (dir string, cached bool, err error)
}

// Platform is the machine a tree is linked for, named the way package metadata
// names it: win32/x64 rather than windows/amd64.
type Platform struct {
	OS   string
	CPU  string
	Libc string
}

// CurrentPlatform describes the machine this process runs on.
func CurrentPlatform() Platform {
	p := Platform{OS: npmOS(runtime.GOOS), CPU: npmCPU(runtime.GOARCH)}
	if p.OS == "linux" {
		p.Libc = "glibc" // the honest default; musl is detected by the host, phase 2
	}
	return p
}

func npmOS(goos string) string {
	switch goos {
	case "windows":
		return "win32"
	case "solaris":
		return "sunos"
	case "ios":
		return "darwin"
	}
	return goos
}

func npmCPU(goarch string) string {
	switch goarch {
	case "amd64":
		return "x64"
	case "386":
		return "ia32"
	case "mips64le":
		return "mips64el"
	case "mipsle":
		return "mipsel"
	}
	return goarch
}

// Allows reports whether a package that declares these os/cpu/libc fields can
// be installed here. It is npm's rule: a value listed outright allows, a
// "!"-prefixed value forbids, and a list of only exclusions allows everything
// it does not name.
func (p Platform) Allows(osList, cpuList, libcList []string) bool {
	if p.OS != "" && !checkList(p.OS, osList) {
		return false
	}
	if p.CPU != "" && !checkList(p.CPU, cpuList) {
		return false
	}
	if p.Libc != "" && len(libcList) > 0 && !checkList(p.Libc, libcList) {
		return false
	}
	return true
}

func checkList(value string, list []string) bool {
	if len(list) == 0 {
		return true
	}
	negated := false
	for _, entry := range list {
		if entry == value {
			return true
		}
		if entry == "!"+value {
			return false
		}
		if entry == "" || entry[0] != '!' {
			negated = true // there are positives, and value is not among them
		}
	}
	return !negated
}

// LinkOptions says what to install where.
type LinkOptions struct {
	// Root is the project directory: node_modules goes directly in it.
	Root string
	// Platform is what os/cpu fields are matched against; the zero value
	// installs whatever the lockfile lists.
	Platform Platform
	// Workers is how many packages may be fetching at once; 0 takes the
	// default.
	Workers int
	// Log receives one line per event worth telling a person about; nil is
	// silent.
	Log func(format string, a ...any)
	// SkipReport leaves the install.report line to the caller. It carries what
	// the link pass spends and also what the install decided about lifecycle
	// scripts, and those run after the tree is placed; install sets this and
	// prints the one line itself when it is done.
	SkipReport bool
}

// defaultFetchWorkers is the size of the fetch pool: how many tarballs are in
// flight at once. A registry round trip is almost all waiting, so the obvious
// reading is "more is better" — Bun keeps 64 connections open for exactly that
// reason (bun.com/blog/behind-the-scenes-of-bun-install).
//
// Measured on the audit's 7-dependency project (14,628 files, cold store) it is
// not: the pool does not stop at the wire, it goes straight into extraction, and
// extraction is 14,628 file creations, which Windows serialises behind its own
// scan of each new file. 16 workers were 140.9 s, 64 workers 140.5 s with 745 s
// of summed extract time against 396 s at 16 — the same wall spent in more
// parallel waiting — and 8 workers, which is what this was, were 109.6 s. So the
// pool stays at 8, and the environment variable below is the way to re-measure
// rather than a knob to turn up.
const defaultFetchWorkers = 8

// AETOX_INSTALL_WORKERS overrides the pool size, which is how a run tries 16,
// 32 and 64 against the same binary rather than trusting one guess.
func envWorkers() int {
	n, err := strconv.Atoi(os.Getenv("AETOX_INSTALL_WORKERS"))
	if err != nil || n < 1 || n > 256 {
		return 0
	}
	return n
}

// LinkStats is what a run did, in the numbers the report carries.
type LinkStats struct {
	Packages  int
	Skipped   int
	Files     int
	Dirs      int
	Hardlinks int
	Copies    int
	Bytes     int64
	Bins      int
	Links     int
	MS        int64
}

// add folds another pass's tally into st, so a run reports one set of numbers
// however many workers produced them.
func (st *LinkStats) add(o LinkStats) {
	st.Packages += o.Packages
	st.Skipped += o.Skipped
	st.Files += o.Files
	st.Dirs += o.Dirs
	st.Hardlinks += o.Hardlinks
	st.Copies += o.Copies
	st.Bytes += o.Bytes
	st.Bins += o.Bins
	st.Links += o.Links
}

// linkTargetPath is the directory a lockfile's link entry points at. The
// lockfile records it relative to the project, as npm does; a path written
// relative to the package that declared it ("file:./x") is read from there.
func linkTargetPath(root, lockPath, resolved string) (string, error) {
	rel := strings.TrimPrefix(strings.TrimSpace(resolved), "file:")
	if rel == "" {
		return "", errors.New("no directory to link to")
	}
	base := root
	if strings.HasPrefix(rel, ".") {
		base = filepath.Join(root, filepath.FromSlash(path.Dir(lockPath)))
	}
	target := rel
	if !filepath.IsAbs(target) {
		target = filepath.Join(base, filepath.FromSlash(rel))
	}
	if _, err := os.Stat(filepath.Join(target, "package.json")); err != nil {
		return "", fmt.Errorf("%s holds no package.json", filepath.ToSlash(rel))
	}
	return target, nil
}

// linkBins writes the shims a linked package's bin field asks for, read from
// the directory the link points at.
func linkBins(root, pkgPath, name, target string, seen map[string]bool) (int, error) {
	b, err := os.ReadFile(filepath.Join(target, "package.json"))
	if err != nil {
		return 0, nil
	}
	var m struct {
		Name string          `json:"name"`
		Bin  json.RawMessage `json:"bin"`
	}
	if err := json.Unmarshal(b, &m); err != nil || len(m.Bin) == 0 {
		return 0, nil
	}
	if m.Name == "" {
		m.Name = name
	}
	return writeBins(root, pkgPath, m.Name, &LockPackage{Bin: m.Bin}, seen)
}

func (o LinkOptions) logf(format string, a ...any) {
	if o.Log != nil {
		o.Log(format, a...)
	}
}

// workers is how many fetches may be in flight at once.
func (o LinkOptions) workers() int {
	if o.Workers > 0 {
		return o.Workers
	}
	if n := envWorkers(); n > 0 {
		return n
	}
	return defaultFetchWorkers
}

// Link builds Root/node_modules out of the lockfile, fetching through f.
func Link(lf *Lockfile, f Fetcher, opt LinkOptions) (LinkStats, error) {
	start := time.Now()
	var st LinkStats
	if opt.Root == "" {
		return st, errors.New("link: no project directory")
	}
	abs, err := filepath.Abs(opt.Root)
	if err != nil {
		return st, err
	}
	if _, err := os.Stat(filepath.Join(abs, "package.json")); err != nil {
		return st, fmt.Errorf("link: %s holds no package.json", abs)
	}
	nm := filepath.Join(abs, "node_modules")
	if err := removeAll(nm); err != nil {
		return st, fmt.Errorf("clear %s: %v", nm, err)
	}
	if err := os.MkdirAll(nm, 0o755); err != nil {
		return st, err
	}

	placed := map[string]bool{}
	bins := map[string]bool{} // bin dir + "/" + name, so the first package wins as in npm
	warm(lf, f, opt.Platform, opt.workers(), opt.logf)
	// The link pass is measured from here, once the wire is done: what is left
	// is the syscalls that build node_modules, which is the number a change to
	// the write path has to move.
	linkStart := time.Now()

	// The pass runs in two phases, because only one of them has an order to
	// keep. Writing a package's files touches no path another package writes,
	// so those syscalls go on the same pool the warm pass used and the wall is
	// the slowest worker's instead of the sum of every package's. Bins are the
	// opposite: they share one directory, npm gives a contested name to the
	// first package that asks for it, and "first" means lockfile order — so
	// they are resolved afterwards, one at a time, in exactly the order the
	// single-pass install met them.
	paths := lf.Paths()
	jobs := make([]linkJob, 0, len(paths))
	for _, p := range paths {
		pkg := lf.Packages[p]
		if !installPath(p) || pkg.Link {
			continue // a workspace directory is described by the lockfile, not installed
		}
		if !opt.Platform.Allows(pkg.OS, pkg.CPU, pkg.Libc) {
			st.Skipped++
			continue
		}
		name := pkg.Name
		if name == "" {
			name = pkgDirName(p)
		}
		jobs = append(jobs, linkJob{path: p, pkg: pkg, name: name})
	}
	linked, fileStats, err := linkFiles(jobs, abs, f, opt)
	st.add(fileStats)
	if err != nil {
		return st, err
	}

	// Phase B: every name, in lockfile order. A workspace entry is a directory
	// link and its bins, which writeBins cannot see because the package is not
	// in the store; everything else that phase A placed gets its shims here.
	for _, p := range paths {
		pkg := lf.Packages[p]
		if !installPath(p) {
			continue // a workspace directory is described by the lockfile, not installed
		}
		if pkg.Link {
			target, err := linkTargetPath(abs, p, pkg.Resolved)
			if err != nil {
				return st, fmt.Errorf("%s: %v", p, err)
			}
			dest := filepath.Join(abs, filepath.FromSlash(p))
			if err := os.MkdirAll(filepath.Dir(dest), 0o755); err != nil {
				return st, err
			}
			if err := makeDirLink(target, dest); err != nil {
				return st, fmt.Errorf("%s: link to %s: %v", p, target, err)
			}
			name := pkg.Name
			if name == "" {
				name = pkgDirName(p)
			}
			n, err := linkBins(abs, p, name, target, bins)
			if err != nil {
				return st, fmt.Errorf("%s: %v", p, err)
			}
			st.Links++
			st.Bins += n
			placed[p] = true
			opt.logf("linked %s -> %s", p, filepath.ToSlash(pkg.Resolved))
			continue
		}
		if !linked[p] {
			// Another platform's build (already counted as skipped), or an
			// optional package the store could not supply (counted where it failed).
			continue
		}
		name := pkg.Name
		if name == "" {
			name = pkgDirName(p)
		}
		placed[p] = true
		n, err := writeBins(abs, p, name, pkg, bins)
		if err != nil {
			return st, fmt.Errorf("%s: %v", p, err)
		}
		st.Bins += n
	}
	if err := writeHiddenLock(abs, lf, placed); err != nil {
		return st, err
	}
	// What is on disk now is what the report carries, so it can be held
	// against another installer's tree file for file.
	files, dirs, err := countTree(nm)
	if err != nil {
		return st, err
	}
	st.Files, st.Dirs = files, dirs
	st.MS = time.Since(start).Milliseconds()
	report.SetLink(time.Since(linkStart), st.Files, st.Hardlinks)
	if !opt.SkipReport {
		report.WriteIfEnabled(os.Stdout)
	}
	return st, nil
}

// linkJob is one package the file pass places: the lockfile path it goes to,
// the entry the lockfile carries for it, and the name its store directory is
// filed under.
type linkJob struct {
	path string
	pkg  *LockPackage
	name string
}

// linkFiles places every job's store tree — files and directories only — on the
// pool the warm pass used, and returns the paths it placed.
//
// A package's files are its own: no other package writes one of those paths, so
// the copies have no order to keep and the wall is the slowest worker's. Bins
// are the opposite and are deliberately not here — they share one directory,
// the first package to ask for a name keeps it, and that is a rule about
// lockfile order which phase B honours.
//
// Counts are tallied per worker and added up once the pool is done, and so are
// the placed paths, so nothing is shared while the workers run. A package that
// fails does not stop the rest; the error returned is the one the lockfile
// meets first, so a broken install reads the same however the workers interleaved.
func linkFiles(jobs []linkJob, root string, f Fetcher, opt LinkOptions) (map[string]bool, LinkStats, error) {
	linked := make(map[string]bool, len(jobs))
	var st LinkStats
	if len(jobs) == 0 {
		return linked, st, nil
	}
	workers := opt.workers()
	if workers > len(jobs) {
		workers = len(jobs)
	}
	type failure struct {
		at  int // the job's place in lockfile order
		err error
	}
	var (
		counts = make([]LinkStats, workers)
		placed = make([][]string, workers)
		fails  = make([][]failure, workers)
		wg     sync.WaitGroup
	)
	queue := make(chan int)
	for w := 0; w < workers; w++ {
		wg.Add(1)
		go func(w int) {
			defer wg.Done()
			own := &counts[w] // this worker's tally, read after the pool is done
			for k := range queue {
				j := jobs[k]
				src, cached, err := f.Ensure(j.name, j.pkg.Version, j.pkg.Integrity)
				if err != nil {
					if j.pkg.Optional {
						own.Skipped++
						opt.logf("skip optional %s@%s: %v", j.name, j.pkg.Version, err)
						continue
					}
					fails[w] = append(fails[w], failure{at: k, err: fmt.Errorf("%s: %v", j.path, err)})
					continue
				}
				if !cached {
					opt.logf("fetched %s@%s", j.name, j.pkg.Version)
				}
				dest := filepath.Join(root, filepath.FromSlash(j.path))
				if err := linkTree(src, dest, own); err != nil {
					fails[w] = append(fails[w], failure{at: k, err: fmt.Errorf("%s: %v", j.path, err)})
					continue
				}
				own.Packages++
				placed[w] = append(placed[w], j.path)
			}
		}(w)
	}
	for k := range jobs {
		queue <- k
	}
	close(queue)
	wg.Wait()

	for w := 0; w < workers; w++ {
		st.add(counts[w])
		for _, p := range placed[w] {
			linked[p] = true
		}
	}
	var first *failure
	for w := 0; w < workers; w++ {
		for i := range fails[w] {
			if first == nil || fails[w][i].at < first.at {
				first = &fails[w][i]
			}
		}
	}
	if first != nil {
		return linked, st, first.err
	}
	return linked, st, nil
}

// warm fetches what the run will need several at a time. A registry round trip
// is almost all waiting, so one download at a time leaves the link idle for
// seconds per package; npm's own installer keeps a connection pool for the same
// reason. Failures are not handled here — the link pass meets each package in
// turn and reports it there, with the optional/pinned distinction that decides
// whether it is fatal.
func warm(lf *Lockfile, f Fetcher, plat Platform, workers int, logf func(string, ...any)) {
	type job struct {
		path string
		pkg  *LockPackage
	}
	jobs := make(chan job)
	var wg sync.WaitGroup
	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for j := range jobs {
				name := j.pkg.Name
				if name == "" {
					name = pkgDirName(j.path)
				}
				if _, _, err := f.Ensure(name, j.pkg.Version, j.pkg.Integrity); err != nil {
					logf("warm %s@%s: %v", name, j.pkg.Version, err)
				}
			}
		}()
	}
	for _, p := range lf.Paths() {
		pkg := lf.Packages[p]
		// A workspace's own entry sits at its directory, not in a node_modules,
		// and a link names a directory that already exists: neither is a
		// download, even when a package of that name and version is published.
		if !installPath(p) || pkg.Link || !plat.Allows(pkg.OS, pkg.CPU, pkg.Libc) {
			continue
		}
		jobs <- job{path: p, pkg: pkg}
	}
	close(jobs)
	wg.Wait()
}

// linkTree hardlinks src into dst, making directories as it goes. A file the
// filesystem refuses to link is copied instead, so a store on one volume still
// serves a project on another.
func linkTree(src, dst string, st *LinkStats) error {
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
			if err := os.MkdirAll(target, 0o755); err != nil {
				return err
			}
			st.Dirs++
			return nil
		}
		if !d.Type().IsRegular() {
			return nil // a link or a device in a package is not part of its files
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		mode := info.Mode().Perm()
		if mode == 0 {
			mode = 0o644
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
			return err
		}
		if err := os.Link(p, target); err == nil {
			st.Hardlinks++
			st.Files++
			st.Bytes += info.Size()
			return nil
		}
		if err := copyFileMode(p, target, mode); err != nil {
			return err
		}
		st.Copies++
		st.Files++
		st.Bytes += info.Size()
		return nil
	})
}

// removeAll deletes a tree without ever walking into a directory link.
// node_modules holds a junction or symlink per workspace package, and a walk
// that followed one would delete the package it points at rather than the link.
func removeAll(dir string) error {
	info, err := os.Lstat(dir)
	if err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return err
	}
	if !info.IsDir() || isDirLink(dir) || info.Mode()&os.ModeSymlink != 0 {
		return os.Remove(dir)
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	for _, e := range entries {
		if err := removeAll(filepath.Join(dir, e.Name())); err != nil {
			return err
		}
	}
	return os.Remove(dir)
}

// countTree reports the files and directories under dir, the numbers another
// tree can be compared with.
func countTree(dir string) (files, dirs int, err error) {
	err = filepath.WalkDir(dir, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if p == dir {
			return nil // the tree's own directory is not one of its entries
		}
		if d.IsDir() {
			dirs++
			return nil
		}
		files++
		return nil
	})
	return files, dirs, err
}

func copyFileMode(src, dst string, mode os.FileMode) error {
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

// writeBins writes the shims a package's bin field asks for into the .bin of
// the node_modules the package sits in, and returns how many files it wrote.
// The shim set is npm's: on Windows a shell script, a .cmd and a .ps1 per name,
// because which one runs depends on who is calling.
func writeBins(root, pkgPath, name string, pkg *LockPackage, seen map[string]bool) (int, error) {
	entries := pkg.binPath(name)
	if len(entries) == 0 {
		return 0, nil
	}
	nmRel := nodeModulesDir(pkgPath)
	binDirRel := path.Join(nmRel, ".bin")
	binDir := filepath.Join(root, filepath.FromSlash(binDirRel))
	if err := os.MkdirAll(binDir, 0o755); err != nil {
		return 0, err
	}
	n := 0
	for _, binName := range sortedKeys(entries) {
		script := path.Clean(entries[binName])
		if binName == "" || strings.ContainsAny(binName, `/\`) || !validRelScript(script) {
			return n, fmt.Errorf("bin %q -> %q is not a path inside the package", binName, entries[binName])
		}
		key := binDirRel + "/" + binName
		if seen[key] {
			continue // a hoisted package already put this name here, and npm keeps the first
		}
		seen[key] = true
		rel := path.Join("..", strings.TrimPrefix(pkgPath, nmRel+"/"), script)
		wrote, err := writeShim(binDir, binName, rel)
		if err != nil {
			return n, err
		}
		n += wrote
	}
	return n, nil
}

// nodeModulesDir is the node_modules a package's path sits in: the directory
// whose .bin holds its bins. A scoped name takes two path segments, so this is
// not path.Dir.
func nodeModulesDir(p string) string {
	return strings.TrimSuffix(p, "/"+pkgDirName(p))
}

// validRelScript accepts a relative path inside a package and nothing that
// could climb out of it.
func validRelScript(p string) bool {
	if p == "" || path.IsAbs(p) || strings.HasPrefix(p, "../") || strings.Contains(p, "/../") {
		return false
	}
	return true
}

// writeShim writes one bin entry and returns how many files that took.
func writeShim(dir, name, rel string) (int, error) {
	winRel := strings.ReplaceAll(rel, "/", `\`)
	unixRel := rel
	if runtime.GOOS != "windows" {
		link := filepath.Join(dir, name)
		_ = os.Remove(link)
		return 1, os.Symlink(filepath.FromSlash(rel), link)
	}
	files := map[string]string{
		name:          shShim(unixRel),
		name + ".cmd": cmdShim(winRel),
		name + ".ps1": ps1Shim(unixRel),
	}
	for _, f := range sortedKeys(files) {
		p := filepath.Join(dir, f)
		if err := os.Remove(p); err != nil && !os.IsNotExist(err) {
			return 0, err
		}
		if err := os.WriteFile(p, []byte(files[f]), 0o755); err != nil {
			return 0, err
		}
	}
	return len(files), nil
}

func shShim(rel string) string {
	return "#!/bin/sh\n" +
		"basedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\n" +
		"\n" +
		"case `uname` in\n" +
		"    *CYGWIN*|*MINGW*|*MSYS*)\n" +
		"        if command -v cygpath > /dev/null 2>&1; then\n" +
		"            basedir=`cygpath -w \"$basedir\"`\n" +
		"        fi\n" +
		"    ;;\n" +
		"esac\n" +
		"\n" +
		"if [ -x \"$basedir/node\" ]; then\n" +
		"  exec \"$basedir/node\"  \"$basedir/" + rel + "\" \"$@\"\n" +
		"else\n" +
		"  exec node  \"$basedir/" + rel + "\" \"$@\"\n" +
		"fi\n"
}

func cmdShim(rel string) string {
	return "@ECHO off\r\n" +
		"GOTO start\r\n" +
		":find_dp0\r\n" +
		"SET dp0=%~dp0\r\n" +
		"EXIT /b\r\n" +
		":start\r\n" +
		"SETLOCAL\r\n" +
		"CALL :find_dp0\r\n" +
		"\r\n" +
		"IF EXIST \"%dp0%\\node.exe\" (\r\n" +
		"  SET \"_prog=%dp0%\\node.exe\"\r\n" +
		") ELSE (\r\n" +
		"  SET \"_prog=node\"\r\n" +
		"  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n" +
		")\r\n" +
		"\r\n" +
		"endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\" + rel + "\" %*\r\n"
}

func ps1Shim(rel string) string {
	head := "#!/usr/bin/env pwsh\n" +
		"$basedir=Split-Path $MyInvocation.MyCommand.Definition -Parent\n" +
		"\n" +
		"$exe=\"\"\n" +
		"if ($PSVersionTable.PSVersion -lt \"6.0\" -or $IsWindows) {\n" +
		"  # Fix case when both the Windows and Linux builds of Node\n" +
		"  # are installed in the same directory\n" +
		"  $exe=\".exe\"\n" +
		"}\n" +
		"$ret=0\n" +
		"if (Test-Path \"$basedir/node$exe\") {\n" +
		"  # Support pipeline input\n" +
		"  if ($MyInvocation.ExpectingInput) {\n" +
		"    $input | & \"$basedir/node$exe\"  \"$basedir/" + rel + "\" $args\n" +
		"  } else {\n" +
		"    & \"$basedir/node$exe\"  \"$basedir/" + rel + "\" $args\n" +
		"  }\n" +
		"  $ret=$LASTEXITCODE\n" +
		"} else {\n" +
		"  # Support pipeline input\n" +
		"  if ($MyInvocation.ExpectingInput) {\n" +
		"    $input | & \"node$exe\"  \"$basedir/" + rel + "\" $args\n" +
		"  } else {\n" +
		"    & \"node$exe\"  \"$basedir/" + rel + "\" $args\n" +
		"  }\n" +
		"  $ret=$LASTEXITCODE\n" +
		"}\n" +
		"exit $ret\n"
	return head
}

// writeHiddenLock records the tree in node_modules/.package-lock.json, as npm
// does: npm reads it next run, and it makes what we wrote inspectable by the
// tool the project already uses.
func writeHiddenLock(root string, lf *Lockfile, placed map[string]bool) error {
	hidden := &Lockfile{
		Name:            lf.Name,
		Version:         lf.Version,
		LockfileVersion: LockfileVersion,
		Requires:        true,
		Packages:        map[string]*LockPackage{},
	}
	paths := make([]string, 0, len(placed))
	for p := range placed {
		paths = append(paths, p)
	}
	sort.Strings(paths)
	for _, p := range paths {
		hidden.Packages[p] = lf.Packages[p]
	}
	b, err := json.MarshalIndent(hidden, "", "  ")
	if err != nil {
		return err
	}
	return writeFileAtomic(filepath.Join(root, "node_modules", ".package-lock.json"), append(b, '\n'), 0o644)
}
