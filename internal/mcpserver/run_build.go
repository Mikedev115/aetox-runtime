package mcpserver

// run_build: a whole web project in one call (docs/A1-TOOL-CONTRACT.md §6).
// Everything is Go — esbuild and the svelte compiler behind the host — so the
// build needs no Node and no extra grant beyond reading the project.

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/bundle"
	"github.com/aetox/aetox-runtime/internal/rtd"
)

// buildPageCap is how many pages the digest names one by one. Past it the first
// line still carries the count and the list ends in one ellipsis, so a
// hundred-page site stays a digest instead of a wall of paths.
const buildPageCap = 20

// runBuildArgs is §6's run_build.
type runBuildArgs struct {
	Dir    string `json:"dir"`
	Out    string `json:"out"`
	Minify bool   `json:"minify"`
}

// runBuild bundles a project and folds what it wrote into one result.
func (s *Server) runBuild(a runBuildArgs) (*ToolResult, error) {
	start := time.Now()
	root := s.projectRoot()
	dir := resolvePath(root, a.Dir)
	out := a.Out
	if strings.TrimSpace(out) == "" {
		out = "dist"
	}
	res := &ToolResult{Lane: laneIsolate}

	// A build reads the project and writes its output: both sides have to be
	// inside what the session granted, and a call may narrow, never widen.
	if fail := s.grantsFail(dir, nil); fail != nil {
		return s.refused(res, start, dir, fail), nil
	}
	if !dirExists(dir) {
		return s.refused(res, start, dir, &Failure{
			Code:    "invalid-arguments",
			Message: fmt.Sprintf("%s is not a directory", relTo(root, dir)),
		}), nil
	}
	outAbs := out
	if !filepath.IsAbs(outAbs) {
		outAbs = filepath.Join(dir, out)
	}
	// The digest prints this path, so it has to be absolute even when the call
	// named a bare "dist" from a session whose root is not absolute. A path the
	// caller already gave in absolute form is kept as written.
	if !filepath.IsAbs(outAbs) {
		if abs, aerr := filepath.Abs(outAbs); aerr == nil {
			outAbs = abs
		}
	}

	rtdPath := s.opts.RtdPath
	if rtdPath == "" {
		if p, derr := rtd.Discover(); derr == nil {
			rtdPath = p
		}
	}
	// The session's project is the store a build borrows svelte from — the same
	// rule `aetox-rt build --store` spells out — so a fixture inside a project
	// builds the way it does from the CLI. A project that carries its own store
	// keeps it, because Root is the fallback.
	store := ""
	if st, serr := os.Stat(filepath.Join(root, ".aetox-rt", "store", "node_modules")); serr == nil && st.IsDir() {
		store = root
	}

	built, err := bundle.Build(bundle.Options{
		Root:   dir,
		OutDir: out,
		Minify: a.Minify,
		Rtd:    rtdPath,
		Store:  store,
		Log:    s.logWriter(),
	})
	res.MS = time.Since(start).Milliseconds()
	// The build runs in this process, so the peak that answers for it is this
	// process's own: psapi on Windows, VmHWM in /proc/self/status on Linux.
	res.RSSPeak = ownPeakRSSMB()
	if err != nil {
		msg := err.Error()
		res.OK = false
		res.Failure = &Failure{Code: "build", Message: msg, Loc: locIn(msg, dir)}
		res.Digest = buildDigest(digestSpec{
			Summary:  "0 pages built, 1 failed",
			Failures: []digestFailure{{Name: relTo(root, dir), Message: msg, Loc: locIn(msg, dir)}},
			Base:     dir,
		})
		return res, nil
	}

	// A page is a document: the *.html files this build wrote under out, at any
	// depth. Everything else it wrote — a hashed bundle, a stylesheet, an asset,
	// a copied public/ file — is a file, and only the second line counts those.
	var pages []string
	for _, f := range built.Files {
		if strings.EqualFold(filepath.Ext(f), ".html") {
			pages = append(pages, f)
		}
	}
	lines := []string{fmt.Sprintf("out %s — %d files in %d ms", outAbs,
		len(built.Files), built.MS)}
	for i, p := range pages {
		if i == buildPageCap {
			lines = append(lines, "…")
			break
		}
		lines = append(lines, p)
	}
	res.OK = true
	res.Digest = buildDigest(digestSpec{
		Summary: fmt.Sprintf("%d pages built, 0 failed", len(pages)),
		Output:  lines,
		Base:    dir,
	})
	return res, nil
}

// ownPeakRSSMB is this process's own peak resident set in MB — the build runs
// in-process, so there is no child whose figure would answer for it — and 0 when
// the platform will not say.
func ownPeakRSSMB() int64 {
	if _, peak, ok := rssSampleMB(os.Getpid()); ok {
		return peak
	}
	return 0
}

// logWriter is where a tool's human progress goes: the session's log, which is
// stderr, never the JSON-RPC stream.
func (s *Server) logWriter() io.Writer { return s.opts.Log }
