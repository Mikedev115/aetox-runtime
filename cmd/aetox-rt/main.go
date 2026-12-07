// Command aetox-rt is the only binary a person types. It drives the aetox-rtd
// host over the v0 JSON-line protocol (docs/RUN-01.md §4), enforces the wall
// guard and the RSS cap, runs a directory of tests over one host, and fills
// the package store from a lockfile.
//
// stdout carries JSON lines only; everything human goes to stderr.
package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/browser"
	"github.com/aetox/aetox-runtime/internal/bundle"
	"github.com/aetox/aetox-runtime/internal/dev"
	"github.com/aetox/aetox-runtime/internal/npmfetch"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/rtd"
	"github.com/aetox/aetox-runtime/internal/runner"
	"github.com/aetox/aetox-runtime/internal/tests"
	"github.com/aetox/aetox-runtime/internal/tscheck"
	"github.com/aetox/aetox-runtime/internal/units"
)

const (
	cliVersion = "0.1.0"
	protocolV  = 0
)

func main() { os.Exit(run(os.Args[1:])) }

func run(args []string) int {
	if len(args) == 0 {
		usage(os.Stderr)
		return 2
	}
	switch args[0] {
	case "run":
		return cmdRun(args[1:])
	case "test":
		return cmdTest(args[1:])
	case "build":
		return cmdBuild(args[1:])
	case "dev":
		return cmdDev(args[1:])
	case "check":
		return cmdCheck(args[1:])
	case "fetch":
		return cmdFetch(args[1:])
	case "version", "--version", "-V":
		return cmdVersion()
	case "help", "-h", "--help":
		usage(os.Stdout)
		return 0
	default:
		failf("unknown command %q", args[0])
		usage(os.Stderr)
		return 2
	}
}

// runtimeTag names the runtime and its version on every result line: a report
// that cannot say who ran the file cannot be reproduced (AETOX-RT-CORE §7.4).
func runtimeTag() string { return "aetox-rt " + cliVersion }

func cmdVersion() int {
	b, err := json.Marshal(struct {
		Name     string `json:"name"`
		Version  string `json:"version"`
		Protocol int    `json:"protocol"`
	}{"aetox-rt", cliVersion, protocolV})
	if err != nil {
		failf("%v", err)
		return 2
	}
	fmt.Fprintln(os.Stdout, string(b))
	return 0
}

func usage(w io.Writer) {
	fmt.Fprint(w, `aetox-rt — run JavaScript and TypeScript on the Aetox runtime

  aetox-rt run  [--deterministic] [--timeout=30s] [--max-heap=64MB]
                [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]... [--allow-env=NAME]...
                [--allow-run=PROGRAM]... [--allow-native=PATH]... <entry> [args...]
  aetox-rt test [--workers=4] [--timeout=30s] [--max-heap=64MB] [--max-rss=0]
                [--deterministic] [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]...
                [--allow-env=NAME]... [--allow-run=PROGRAM]... [--allow-native=PATH]...
                [--verbose] [--include=GLOB] <dir>...
  aetox-rt build [--out=dist] [--minify] <dir>
                bundle every *.html at <dir> into <dir>/dist
  aetox-rt check [--project=tsconfig.json] [--timeout=300s] <dir>
                the project's own TypeScript compiler, run as a job
  aetox-rt dev [--addr=127.0.0.1:0] [--out=<dir>/.aetox-rt/dev] <dir>
                serve the project, rebuild on change, reload the page
  aetox-rt fetch [--lock=aetox.lock.json] [--refresh]
  aetox-rt version

Without an allow flag nothing is granted. The host is found via $AETOX_RTD, else
beside aetox-rt, else in target/release. stdout is JSON lines only; human output
is stderr.
A bare --allow-net=HOST covers every port on that host; HOST:PORT covers one.
A host name is refused when it resolves only to a loopback, private or
link-local address unless the grant itself names such an address.
`)
}

func failf(format string, a ...any) {
	fmt.Fprintf(os.Stderr, "aetox-rt: "+format+"\n", a...)
}

// stringList is a flag that may be repeated.
type stringList []string

func (s *stringList) String() string { return strings.Join(*s, ",") }

func (s *stringList) Set(v string) error {
	*s = append(*s, v)
	return nil
}

// common is what run and test both take.
type common struct {
	deterministic bool
	timeout       time.Duration
	heapMB        int64
	maxRSSMB      int64
	workers       int
	allowFS       stringList
	allowNet      stringList
	allowEnv      stringList
	allowRun      stringList
	allowNative   stringList
}

func (c *common) bind(fs *flag.FlagSet) {
	fs.BoolVar(&c.deterministic, "deterministic", false, "fix the clock and the seed")
	fs.String("timeout", "30s", "per job timeout")
	fs.String("max-heap", "64MB", "per job V8 heap cap")
	fs.String("max-rss", "0", "per process RSS cap, 0 disables")
	fs.IntVar(&c.workers, "workers", 1, "recorded for the report; Slice 1 runs jobs one at a time")
	fs.Var(&c.allowFS, "allow-fs", "grant fs access to PATH (repeatable)")
	fs.Var(&c.allowNet, "allow-net", "grant net access to HOST[:PORT] (repeatable)")
	fs.Var(&c.allowEnv, "allow-env", "grant reading env NAME (repeatable)")
	fs.Var(&c.allowRun, "allow-run", "grant child_process access to PROGRAM (repeatable, * for any)")
	fs.Var(&c.allowNative, "allow-native", "grant loading a .node addon at PATH (repeatable, * for any)")
}

// finish parses the duration and size flags that bind() left as strings.
func (c *common) finish(fs *flag.FlagSet) error {
	ts := fs.Lookup("timeout").Value.String()
	d, err := units.Duration(ts)
	if err != nil {
		return err
	}
	c.timeout = d
	h, err := units.SizeMB(fs.Lookup("max-heap").Value.String())
	if err != nil {
		return err
	}
	c.heapMB = h
	m, err := units.SizeMB(fs.Lookup("max-rss").Value.String())
	if err != nil {
		return err
	}
	c.maxRSSMB = m
	return nil
}

func newFlagSet(name string) *flag.FlagSet {
	fs := flag.NewFlagSet(name, flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	return fs
}

func cmdRun(args []string) int {
	fs := newFlagSet("run")
	var c common
	c.bind(fs)
	if err := fs.Parse(args); err != nil {
		failf("run: %v", err)
		return 2
	}
	if err := c.finish(fs); err != nil {
		failf("run: %v", err)
		return 2
	}
	rest := fs.Args()
	if len(rest) == 0 {
		failf("run: missing <entry>")
		return 2
	}
	entry, argv := rest[0], rest[1:]
	cwd, err := os.Getwd()
	if err != nil {
		failf("run: %v", err)
		return 2
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("%v", err)
		return 2
	}
	out := func(raw []byte) {
		os.Stdout.Write(raw)
		os.Stdout.Write([]byte("\n"))
	}
	rn := runner.New(runner.Options{
		RtdPath:       rtdPath,
		Cwd:           cwd,
		Timeout:       c.timeout,
		HeapMB:        c.heapMB,
		MaxRSSMB:      c.maxRSSMB,
		Deterministic: c.deterministic,
		AllowFS:       c.allowFS,
		AllowNet:      c.allowNet,
		AllowEnv:      c.allowEnv,
		AllowRun:      c.allowRun,
		AllowNative:   c.allowNative,
		Stdout:        os.Stdout,
		Stderr:        os.Stderr,
		OnEvent:       out,
	})
	term := rn.Job(entry, argv)
	rn.Close()

	switch term.Ev {
	case "job.result":
		out(term.Raw)
		if term.OK {
			return 0
		}
		return 1
	case "job.error":
		out(term.Raw)
		return 1
	case "job.killed":
		if term.Raw != nil {
			out(term.Raw)
		} else {
			out(protocolKilled(1, term.Reason, term.MS))
		}
		return 1
	default:
		failf("run: %s", term.Internal)
		return 2
	}
}

func cmdTest(args []string) int {
	fs := newFlagSet("test")
	var c common
	c.bind(fs)
	verbose := fs.Bool("verbose", false, "also print the host's event lines")
	include := fs.String("include", "", "only files whose name matches this glob, e.g. '*.test.ts'")
	dom := fs.String("dom", "auto", "send a test that needs a DOM to a real browser: auto|always|never")
	if err := fs.Parse(args); err != nil {
		failf("test: %v", err)
		return 2
	}
	if err := c.finish(fs); err != nil {
		failf("test: %v", err)
		return 2
	}
	rest := fs.Args()
	if len(rest) == 0 {
		failf("test: want a <dir> or one or more files")
		return 2
	}
	var files []string
	for _, arg := range rest {
		st, err := os.Stat(arg)
		if err != nil {
			failf("test: %v", err)
			return 2
		}
		if !st.IsDir() {
			files = append(files, arg)
			continue
		}
		found, err := runner.Discover(arg)
		if err != nil {
			failf("test: %v", err)
			return 2
		}
		files = append(files, found...)
	}
	if *include != "" {
		kept := files[:0]
		for _, f := range files {
			if ok, _ := filepath.Match(*include, filepath.Base(f)); ok {
				kept = append(kept, f)
			}
		}
		files = kept
	}
	if len(files) == 0 {
		failf("test: no .ts/.mts/.js/.mjs files in %s", strings.Join(rest, " "))
		return 2
	}
	cwd, err := os.Getwd()
	if err != nil {
		failf("test: %v", err)
		return 2
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("%v", err)
		return 2
	}
	var event func([]byte)
	if *verbose {
		event = func(raw []byte) {
			os.Stdout.Write(raw)
			os.Stdout.Write([]byte("\n"))
		}
	}
	rn := runner.New(runner.Options{
		RtdPath:       rtdPath,
		Cwd:           cwd,
		Timeout:       c.timeout,
		HeapMB:        c.heapMB,
		MaxRSSMB:      c.maxRSSMB,
		Deterministic: c.deterministic,
		AllowFS:       c.allowFS,
		AllowNet:      c.allowNet,
		AllowEnv:      c.allowEnv,
		AllowRun:      c.allowRun,
		AllowNative:   c.allowNative,
		Workers:       c.workers,
		Stdout:        os.Stdout,
		Stderr:        os.Stderr,
		OnEvent:       event,
	})
	// A file that imports 'vitest' is run by the test runner: the host answers
	// 'vitest' itself and the driver reports every test. Everything else keeps
	// the plain path — run the file, read the exit.
	var plain []string
	isSuite := map[string]bool{}
	isDOM := map[string]bool{}
	for _, f := range files {
		raw, rerr := os.ReadFile(f)
		if rerr == nil && tests.HasVitestImport(raw) {
			isSuite[f] = true
			switch *dom {
			case "always":
				isDOM[f] = true
			case "never":
			default:
				// auto: the import that asks for a document is the signal.
				isDOM[f] = tests.NeedsDOM(raw)
			}
			continue
		}
		plain = append(plain, f)
	}

	start := time.Now()
	plainResults, testErr := rn.Test(plain)
	rn.Close()

	results := make([]runner.TestResult, 0, len(files))
	next := 0
	var suite *tests.Suite
	var domRunner *browser.Runner
	var browserPath string
	for _, f := range files {
		if !isSuite[f] {
			results = append(results, plainResults[next])
			next++
			continue
		}
		if isDOM[f] {
			if domRunner == nil {
				domRunner, err = browser.NewRunner(browser.Options{Root: cwd, Rtd: rtdPath})
				if err != nil {
					failf("test: %v", err)
					return 2
				}
				browserPath = domRunner.Browser()
			}
			raw, berr := domRunner.RunFile(f)
			var rep tests.Report
			if berr == nil {
				berr = json.Unmarshal(raw, &rep)
			}
			results = append(results, reportResult(f, rep, berr))
			continue
		}
		if suite == nil {
			suite = tests.NewSuite(rtdPath, cwd, c.timeout)
		}
		rep, serr := suite.RunFile(f)
		results = append(results, reportResult(f, rep, serr))
	}
	if suite != nil {
		suite.Close()
	}
	if domRunner != nil {
		domRunner.Close()
	}
	wall := time.Since(start).Milliseconds()
	hosts := rn.Hosts()
	if suite != nil {
		hosts += suite.Hosts()
	}

	var passed, failed, timeouts, killed, internal int
	for _, res := range results {
		line := struct {
			V       int           `json:"v"`
			Ev      string        `json:"ev"`
			File    string        `json:"file"`
			OK      bool          `json:"ok"`
			MS      int64         `json:"ms"`
			Code    string        `json:"code,omitempty"`
			Reason  string        `json:"reason,omitempty"`
			Message string        `json:"message,omitempty"`
			Loc     *protocol.Loc `json:"loc,omitempty"`
			Runtime string        `json:"runtime"`
		}{protocolV, "test", res.File, res.OK, res.MS, res.Code, res.Reason, res.Internal, res.Loc, runtimeTag()}
		b, err := json.Marshal(line)
		if err != nil {
			failf("test: %v", err)
			return 2
		}
		fmt.Fprintln(os.Stdout, string(b))

		switch {
		case res.OK:
			passed++
		case res.Reason == "timeout":
			timeouts++
		case res.Reason != "":
			killed++
		case res.Code == "internal":
			internal++
		default:
			failed++
		}
	}

	mechanism := "none"
	if c.maxRSSMB > 0 {
		mechanism = "watchdog"
	}
	rep := struct {
		V          int    `json:"v"`
		Ev         string `json:"ev"`
		Total      int    `json:"total"`
		Passed     int    `json:"passed"`
		Failed     int    `json:"failed"`
		Timeouts   int    `json:"timeouts"`
		Killed     int    `json:"killed"`
		Hosts      int    `json:"hosts"`
		PeakRSSMB  int64  `json:"peak_rss_mb"`
		Mechanism  string `json:"mechanism"`
		WallMS     int64  `json:"wall_ms"`
		Workers    int    `json:"workers"`
		Internal   int    `json:"internal"`
		Kills      int    `json:"kills"`
		MaxRSSMB   int64  `json:"max_rss_mb"`
		RunnerPeak int64  `json:"runner_peak_rss_mb"`
		Execution  string `json:"execution"`
		Browser    string `json:"browser,omitempty"`
		Runtime    string `json:"runtime"`
	}{
		V: protocolV, Ev: "report",
		Total: len(results), Passed: passed, Failed: failed,
		Timeouts: timeouts, Killed: killed, Hosts: hosts,
		PeakRSSMB: rn.PeakRSSMB(), Mechanism: mechanism, WallMS: wall,
		Workers: c.workers, Internal: internal, Kills: rn.Kills(),
		MaxRSSMB: c.maxRSSMB, RunnerPeak: rn.SelfPeakRSSMB(),
		Execution: executionMode(c.workers),
		Browser:   browserPath,
		Runtime:   runtimeTag(),
	}
	b, err := json.Marshal(rep)
	if err != nil {
		failf("test: %v", err)
		return 2
	}
	fmt.Fprintln(os.Stdout, string(b))

	if testErr != nil {
		failf("test: %v", testErr)
		return 2
	}
	if passed != len(results) {
		return 1
	}
	return 0
}

// reportResult folds what a test file's report said into one result line: a
// run that could not happen, a load that failed, the first test that failed, or
// the pass — in that order, because only the first is the reason.
func reportResult(file string, rep tests.Report, err error) runner.TestResult {
	res := runner.TestResult{File: file}
	switch {
	case err != nil:
		res.Code = "internal"
		res.Internal = err.Error()
	case rep.LoadError != "":
		res.Code = "load"
		res.Internal = rep.LoadError
	case rep.Failed > 0:
		res.Code = "tests"
		if len(rep.Failures) > 0 {
			res.Internal = rep.Failures[0].Name + ": " + rep.Failures[0].Message
		}
	default:
		res.OK = true
	}
	return res
}

// cmdCheck runs the project's TypeScript compiler as a job and reports its
// diagnostics. It exits 1 when the compiler found an error, 0 when it found
// none, and 2 when the check could not run at all — the three answers a caller
// waiting on a type check must be able to tell apart.
func cmdCheck(args []string) int {
	fs := newFlagSet("check")
	project := fs.String("project", "tsconfig.json", "the tsconfig to compile")
	timeout := fs.String("timeout", "300s", "how long the compiler may take")
	if err := fs.Parse(args); err != nil {
		failf("check: %v", err)
		return 2
	}
	if fs.NArg() != 1 {
		failf("check: want exactly one <dir>")
		return 2
	}
	d, derr := units.Duration(*timeout)
	if derr != nil {
		failf("check: %v", derr)
		return 2
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("%v", err)
		return 2
	}
	root := fs.Arg(0)
	res, err := tscheck.Run(rtdPath, root, *project, d)
	if err != nil {
		failf("check: %v", err)
		return 2
	}
	line, _ := json.Marshal(struct {
		V       int      `json:"v"`
		Ev      string   `json:"ev"`
		OK      bool     `json:"ok"`
		Errors  int      `json:"errors"`
		Files   int      `json:"files"`
		First   []string `json:"first,omitempty"`
		Runtime string   `json:"runtime"`
	}{protocolV, "check", res.Errors == 0, res.Errors, res.Files, res.First, runtimeTag()})
	fmt.Fprintln(os.Stdout, string(line))
	if res.Errors > 0 {
		return 1
	}
	return 0
}

// cmdDev serves a project and keeps the build current. It prints the address as
// one JSON line and then runs until it is killed: stdout stays JSON-only like
// every other verb.
func cmdDev(args []string) int {
	fs := newFlagSet("dev")
	addr := fs.String("addr", "127.0.0.1:0", "listen address")
	out := fs.String("out", "", "where builds land (default <dir>/.aetox-rt/dev)")
	store := fs.String("store", "", "project whose store holds svelte (default: the project)")
	if err := fs.Parse(args); err != nil {
		failf("dev: %v", err)
		return 2
	}
	if fs.NArg() != 1 {
		failf("dev: want exactly one <dir>")
		return 2
	}
	rtdPath, _ := rtd.Discover()
	s, err := dev.Start(dev.Options{
		Root:  fs.Arg(0),
		Out:   *out,
		Rtd:   rtdPath,
		Store: *store,
		Addr:  *addr,
		Log:   os.Stderr,
	})
	if err != nil {
		failf("dev: %v", err)
		return 1
	}
	line, _ := json.Marshal(struct {
		V       int    `json:"v"`
		Ev      string `json:"ev"`
		URL     string `json:"url"`
		Root    string `json:"root"`
		Runtime string `json:"runtime"`
	}{protocolV, "dev", s.URL(), fs.Arg(0), runtimeTag()})
	fmt.Fprintln(os.Stdout, string(line))
	select {}
}

func cmdFetch(args []string) int {
	fs := newFlagSet("fetch")
	lock := fs.String("lock", "aetox.lock.json", "lockfile to install")
	refresh := fs.Bool("refresh", false, "re-download even when the store matches")
	if err := fs.Parse(args); err != nil {
		failf("fetch: %v", err)
		return 2
	}
	if fs.NArg() != 0 {
		failf("fetch: unexpected argument %q", fs.Arg(0))
		return 2
	}
	cwd, err := os.Getwd()
	if err != nil {
		failf("fetch: %v", err)
		return 2
	}
	entries, err := npmfetch.ReadLock(*lock)
	if err != nil {
		failf("fetch: %v", err)
		return 2
	}
	store := npmfetch.OpenStore(cwd)
	store.Refresh = *refresh
	lines, fetchErr := store.Fetch(entries)
	bad := 0
	for _, l := range lines {
		b, err := json.Marshal(l)
		if err != nil {
			failf("fetch: %v", err)
			return 2
		}
		fmt.Fprintln(os.Stdout, string(b))
		if !l.OK {
			bad++
			failf("fetch: %s@%s: %s", l.Name, l.Version, l.Error)
		}
	}
	if fetchErr != nil {
		return 1
	}
	if bad > 0 {
		return 1
	}
	return 0
}

// cmdBuild bundles a project: every *.html at its root is an entry, and the
// modules those pages name are hashed into dist/assets. One JSON line per file
// written, then one result line; stdout stays JSON-only like every other verb.
func cmdBuild(args []string) int {
	fs := newFlagSet("build")
	out := fs.String("out", "dist", "output directory, relative to the project")
	minify := fs.Bool("minify", false, "minify the output")
	store := fs.String("store", "", "project whose package store holds svelte (default: the project)")
	if err := fs.Parse(args); err != nil {
		failf("build: %v", err)
		return 2
	}
	if fs.NArg() != 1 {
		failf("build: want exactly one <dir>")
		return 2
	}
	rtdPath, _ := rtd.Discover()
	res, err := bundle.Build(bundle.Options{
		Root:   fs.Arg(0),
		OutDir: *out,
		Minify: *minify,
		Log:    os.Stderr,
		Rtd:    rtdPath,
		Store:  *store,
	})
	if err != nil {
		failf("build: %v", err)
		return 1
	}
	for _, f := range res.Files {
		line, merr := json.Marshal(struct {
			V    int    `json:"v"`
			Ev   string `json:"ev"`
			File string `json:"file"`
		}{protocolV, "out", f})
		if merr != nil {
			failf("build: %v", merr)
			return 2
		}
		fmt.Fprintln(os.Stdout, string(line))
	}
	line, merr := json.Marshal(struct {
		V     int    `json:"v"`
		Ev    string `json:"ev"`
		OK    bool   `json:"ok"`
		Files int    `json:"files"`
		MS    int64  `json:"ms"`
	}{protocolV, "build.result", true, len(res.Files), res.MS})
	if merr != nil {
		failf("build: %v", merr)
		return 2
	}
	fmt.Fprintln(os.Stdout, string(line))
	return 0
}

// protocolKilled builds the killed line used when the CLI, not the host,
// ended the job.
func protocolKilled(id int, reason string, ms int64) []byte {
	l := struct {
		V       int    `json:"v"`
		Ev      string `json:"ev"`
		ID      int    `json:"id"`
		Reason  string `json:"reason"`
		MS      int64  `json:"ms"`
		Runtime string `json:"runtime"`
	}{protocolV, "job.killed", id, reason, ms, runtimeTag()}
	b, err := json.Marshal(l)
	if err != nil {
		return []byte(`{"v":0,"ev":"job.killed","id":0,"reason":"internal","ms":0}`)
	}
	return b
}
