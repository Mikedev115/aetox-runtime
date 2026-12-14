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
	"runtime"
	"runtime/debug"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/browser"
	"github.com/aetox/aetox-runtime/internal/bundle"
	"github.com/aetox/aetox-runtime/internal/dev"
	"github.com/aetox/aetox-runtime/internal/npmfetch"
	"github.com/aetox/aetox-runtime/internal/pkg"
	"github.com/aetox/aetox-runtime/internal/pkg/report"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/rtd"
	"github.com/aetox/aetox-runtime/internal/runner"
	"github.com/aetox/aetox-runtime/internal/tests"
	"github.com/aetox/aetox-runtime/internal/tscheck"
	"github.com/aetox/aetox-runtime/internal/units"
)

const (
	cliVersion = "0.2.0"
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
	case "compile":
		return cmdCompile(args[1:])
	case "build":
		return cmdBuild(args[1:])
	case "dev":
		return cmdDev(args[1:])
	case "check":
		return cmdCheck(args[1:])
	case "fetch":
		return cmdFetch(args[1:])
	case "mcp":
		return cmdMCP(args[1:])
	case "replay":
		return cmdReplay(args[1:])
	case "install":
		return cmdInstall(args[1:])
	case "run-script":
		// `aetox-rt run <script>` forwards here once the front door has found
		// the name in the nearest package.json; so does `x`'s shim check.
		return cmdRunScript(args[1:])
	case "x", "bunx":
		// npx/bunx's own name for it, and the one the brief asks for.
		return cmdX(args[1:])
	case "version", "--version", "-V":
		return cmdVersion()
	case "help", "-h", "--help":
		usage(os.Stdout)
		return 0
	default:
		// node's eval flags are spelled before any script, and `run` is never
		// typed with them: `aetox-rt --allow-fs=. -p "1+2"` is the whole verb.
		if hasEvalFlag(args) {
			return cmdEval(args)
		}
		failf("unknown command %q", args[0])
		usage(os.Stderr)
		return 2
	}
}

// runtimeTag names the runtime and its version on every result line: a report
// that cannot say who ran the file cannot be reproduced (AETOX-RT-CORE §7.4).
func runtimeTag() string { return "aetox-rt " + cliVersion }

// hasEvalFlag reports whether args ask for node's -e/--eval or -p/--print
// before any positional argument, which is what makes the eval verb out of an
// invocation that starts with flags. A well-formed eval puts its code right
// after the flag, so the scan that matters stops at the first non-flag.
func hasEvalFlag(args []string) bool {
	for _, a := range args {
		if !strings.HasPrefix(a, "-") || a == "--" {
			return false
		}
		switch {
		case a == "-e", a == "--eval", a == "-p", a == "--print":
			return true
		case strings.HasPrefix(a, "-e="), strings.HasPrefix(a, "--eval="),
			strings.HasPrefix(a, "-p="), strings.HasPrefix(a, "--print="):
			return true
		}
	}
	return false
}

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

  aetox-rt run  [--deterministic] [--timeout=30s] [--max-heap=64MB] [--watch]
                [--audit=FILE] [--coverage[=DIR]]
                [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]... [--allow-env=NAME]...
                [--allow-run=PROGRAM]... [--allow-native=PATH]... <entry> [args...]
                --watch re-runs the entry when its directory tree changes,
                until Ctrl+C; a run that fails does not stop it
                --coverage writes V8 precise coverage as lcov.info into DIR
                (default ./coverage) and one summary line per file on stderr
  aetox-rt [the same flags] -e <code> [args...]
  aetox-rt [the same flags] -p <expression> [args...]
                run code from the command line instead of a file: -e runs it,
                -p runs it and prints the value, node -p style; also
                --eval/--print. The code is a CommonJS file written next to
                the job and removed after it, so require('./x') resolves
                against the current directory as node -e does
  aetox-rt test [--workers=4] [--timeout=300s] [--max-heap=64MB] [--max-rss=0]
                [--deterministic] [--coverage[=DIR]]
                [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]...
                [--allow-env=NAME]... [--allow-run=PROGRAM]... [--allow-native=PATH]...
                [--verbose] [--include=GLOB] <dir>...
                AETOX_TEST_GRANT=DIR[;DIR...] lets a test's host read DIR,
                outside <dir>; unset (the default) grants nothing beyond it
  aetox-rt compile [-o FILE] [--minify] [--host=FILE] <entry>
                bundle the entry into the host binary and write FILE (default:
                <entry name>.exe): the result runs the program with no source
                beside it, exactly as "aetox-rt run <entry>" does
  aetox-rt build [--out=dist] [--minify] <dir>
                bundle every *.html at <dir> into <dir>/dist
  aetox-rt check [--project=tsconfig.json] [--timeout=300s] <dir>
                the project's own TypeScript compiler, run as a job
  aetox-rt dev [--addr=127.0.0.1:0] [--out=<dir>/.aetox-rt/dev] <dir>
                serve the project, rebuild on change, reload the page
  aetox-rt mcp [--cwd=DIR] [--audit=FILE] [--allow-fs=PATH]...
                [--allow-net=HOST[:PORT]]... [--allow-env=NAME]...
                serve run_js to an MCP client over stdio (JSON-RPC 2.0, one
                JSON object per line); the result is docs/A1-TOOL-CONTRACT.md
  aetox-rt replay <audit-file>:<job>
                run one job again from the record aetox-rt run --audit or
                aetox-rt mcp --audit wrote: same entry, argv, grants, limits and
                clock/seed. crypto.randomBytes, randomUUID and Math.random come
                from the job's seeded PRNG, so a deterministic job replays
                identically; a job that reads the OS directly (files, network,
                process.pid) may not
  aetox-rt fetch [--lock=aetox.lock.json] [--refresh]
  aetox-rt install [--frozen] [--lock=FILE] [--store=DIR] [--refresh] [--verbose]
                [--allow-scripts=NAME[,NAME...]|*] [--ignore-scripts]
                [--script-timeout=300s]
                install the dependencies package.json names, from the registry,
                without npm; --frozen installs exactly what the lockfile records;
                workspaces and file: directories are linked, not copied; no
                lifecycle script runs unless --allow-scripts names its package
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
	// D1: `--json` asks for the host's event lines; without it the run paths
	// print the program's own bytes. `-A`/`--allow-all` is Deno's single flag
	// for every grant at once.
	jsonOut  bool
	allowAll bool
}

func (c *common) bind(fs *flag.FlagSet) {
	fs.BoolVar(&c.deterministic, "deterministic", false, "fix the clock and the seed")
	fs.String("timeout", "30s", "per job timeout")
	fs.String("max-heap", "64MB", "per job V8 heap cap")
	fs.String("max-rss", "0", "per process RSS cap, 0 disables")
	fs.IntVar(&c.workers, "workers", 4, "test files run at once; each worker owns one host and one page")
	fs.Var(&c.allowFS, "allow-fs", "grant fs access to PATH (repeatable)")
	fs.Var(&c.allowNet, "allow-net", "grant net access to HOST[:PORT] (repeatable)")
	fs.Var(&c.allowEnv, "allow-env", "grant reading env NAME (repeatable)")
	fs.Var(&c.allowRun, "allow-run", "grant child_process access to PROGRAM (repeatable, * for any)")
	fs.Var(&c.allowNative, "allow-native", "grant loading a .node addon at PATH (repeatable, * for any)")
	fs.BoolVar(&c.jsonOut, "json", false, "print the host's JSON event lines instead of the program's own output")
	fs.BoolVar(&c.allowAll, "allow-all", false, "grant everything: fs, net, env, run and native (Deno's -A)")
	fs.BoolVar(&c.allowAll, "A", false, "grant everything (shorthand for --allow-all)")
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

// runArgs is the flag list the in-process `run` front door takes, built from
// what this binary parsed: one spelling of a grant, so `-A` and five
// `--allow-*` flags cannot mean two different things depending on the verb.
func (c common) runArgs() []string {
	out := []string{"--timeout=" + c.timeout.String(), "--max-heap=" + fmt.Sprintf("%dMB", c.heapMB)}
	if c.deterministic {
		out = append(out, "--deterministic")
	}
	if c.jsonOut {
		out = append(out, "--json")
	}
	if c.allowAll {
		out = append(out, "--allow-all")
		return out
	}
	for _, g := range c.allowFS {
		out = append(out, "--allow-fs="+g)
	}
	for _, g := range c.allowNet {
		out = append(out, "--allow-net="+g)
	}
	for _, g := range c.allowEnv {
		out = append(out, "--allow-env="+g)
	}
	for _, g := range c.allowRun {
		out = append(out, "--allow-run="+g)
	}
	for _, g := range c.allowNative {
		out = append(out, "--allow-native="+g)
	}
	return out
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
	watch := fs.Bool("watch", false, "re-run when the entry's directory tree changes, until Ctrl+C")
	auditPath := fs.String("audit", "", "write a replay record per job and the host's grant decisions to this JSONL file")
	var cov covFlag
	fs.Var(&cov, "coverage", "write V8 precise coverage as lcov.info into DIR (default ./coverage)")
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
	if *watch {
		if cov.set {
			// One report per run would erase the one before it: a watch that
			// overwrites lcov.info is not a report of anything.
			failf("run: --coverage cannot be combined with --watch")
			return 2
		}
		return watchRun(c, cwd, rtdPath, entry, argv)
	}
	if err := cov.prepare(); err != nil {
		failf("run: --coverage: %v", err)
		return 2
	}
	term := execJob(c, cwd, rtdPath, entry, argv, *auditPath)
	printTerminal(term)
	if err := cov.verify(); err != nil {
		failf("run: %v", err)
		return 2
	}
	return jobExit("run", term)
}

// execJob runs one entry on a host of its own and says how it ended. Every
// event the host writes on the way reaches stdout as it arrives, in the shape
// it has always had; the terminal event is left to the caller, so -p can read
// it before it is shown. `run`, `-e`/`-p` and `run --watch` all come through
// here, which is what keeps their flags, grants and error lines one thing.
func execJob(c common, cwd, rtdPath, entry string, argv []string, auditPath string) runner.Terminal {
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
		AuditPath:     auditPath,
		Stdout:        os.Stdout,
		Stderr:        os.Stderr,
		OnEvent:       out,
	})
	term := rn.Job(entry, argv)
	rn.Close()
	return term
}

// printTerminal writes the job's last line: the host's own, or the killed line
// the CLI builds when it was the CLI that ended the job.
func printTerminal(term runner.Terminal) {
	out := func(raw []byte) {
		os.Stdout.Write(raw)
		os.Stdout.Write([]byte("\n"))
	}
	switch term.Ev {
	case "job.result", "job.error":
		out(term.Raw)
	case "job.killed":
		if term.Raw != nil {
			out(term.Raw)
		} else {
			out(protocolKilled(1, term.Reason, term.MS))
		}
	}
}

// jobExit is the status the verb exits with for a terminal event: a job that
// ran is the job's own 0 or 1, a job that could not be run at all is 2.
func jobExit(verb string, term runner.Terminal) int {
	switch term.Ev {
	case "job.result":
		if term.OK {
			return 0
		}
		return 1
	case "job.error", "job.killed":
		return 1
	}
	failf("%s: %s", verb, term.Internal)
	return 2
}

// testLine is the NDJSON line one finished test file becomes. It is written the
// moment that file ends — or, under --deterministic, in file order after the
// last one — and keeps the schema a caller already parses.
type testLine struct {
	V    int    `json:"v"`
	Ev   string `json:"ev"`
	File string `json:"file"`
	OK   bool   `json:"ok"`
	MS   int64  `json:"ms"`
	// Skipped is how many tests in the file were skipped. It stays out of the
	// line while it is zero, which is every run that skips nothing.
	Skipped int           `json:"skipped,omitempty"`
	Code    string        `json:"code,omitempty"`
	Reason  string        `json:"reason,omitempty"`
	Message string        `json:"message,omitempty"`
	Loc     *protocol.Loc `json:"loc,omitempty"`
	Via     string        `json:"via,omitempty"`
	Runtime string        `json:"runtime"`
}

func newTestLine(res runner.TestResult) testLine {
	return testLine{
		V:       protocolV,
		Ev:      "test",
		File:    res.File,
		OK:      res.OK,
		MS:      res.MS,
		Skipped: res.Skipped,
		Code:    res.Code,
		Reason:  res.Reason,
		Message: res.Internal,
		Loc:     res.Loc,
		Via:     res.Via,
		Runtime: runtimeTag(),
	}
}

func cmdTest(args []string) int {
	fs := newFlagSet("test")
	var c common
	c.bind(fs)
	verbose := fs.Bool("verbose", false, "also print the host's event lines")
	include := fs.String("include", "", "only files whose name matches this glob, e.g. '*.test.ts'")
	dom := fs.String("dom", "auto", "where a test that needs a DOM runs: auto|always|never|host|hybrid|browser (auto: a project that declares jsdom or happy-dom runs in the host)")
	var cov covFlag
	fs.Var(&cov, "coverage", "write V8 precise coverage as lcov.info into DIR (default ./coverage)")
	if err := fs.Parse(args); err != nil {
		failf("test: %v", err)
		return 2
	}
	if err := c.finish(fs); err != nil {
		failf("test: %v", err)
		return 2
	}
	// bind's --timeout is one job's budget, which is what `run` needs; a test
	// file is a sequence of jobs and its budget belongs to the file
	// (SuiteOptions.Timeout). A run that was not told one leaves it to the
	// suite instead of inheriting run's 30 s.
	sawTimeout := false
	fs.Visit(func(f *flag.Flag) {
		if f.Name == "timeout" {
			sawTimeout = true
		}
	})
	if !sawTimeout {
		c.timeout = tests.DefaultTimeout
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
	// The environment the project declares decides two things, and is read
	// before the library because the environment is what names it: under
	// --dom=auto a project that declares jsdom or happy-dom runs its DOM files
	// in the host, and one that declares nothing keeps the browser the import
	// scan chose. aetox.config.json's test.environment comes first, then the
	// text of vite.config.{ts,js,mjs}; a file's @vitest-environment docblock
	// wins over both.
	projectEnv := tests.ProjectEnvironment(cwd)
	mode := *dom
	inHostMode := mode == "host" || mode == "hybrid"
	// One library per environment, found before the run: a run that cannot
	// find one fails here rather than 584 times. host and hybrid keep the one
	// library those flags have always used; under auto the environment the
	// project (or the file) declares names it.
	domLibs := map[string]tests.DOMLookup{}
	domLibFor := func(env string) (tests.DOMLookup, error) {
		if l, ok := domLibs[env]; ok {
			return l, nil
		}
		l, lerr := tests.DOMLibrary(cwd, env)
		if lerr != nil {
			return tests.DOMLookup{}, lerr
		}
		domLibs[env] = l
		if l.Fallback {
			fmt.Fprintf(os.Stderr, "test: %s is not installed for the host; using %s\n", l.Wanted, domTag(l))
		}
		return l, nil
	}
	if inHostMode {
		if _, lerr := domLibFor("happy-dom"); lerr != nil {
			failf("test: --dom=%s: %v", mode, lerr)
			return 2
		}
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("%v", err)
		return 2
	}
	if cov.set && c.workers > 1 {
		// Every host writes the report when it exits, and two hosts exiting
		// together would each merge into the file the other is writing. One
		// host is one writer; more than one is refused by name, never silently
		// losing a file's numbers.
		failf("test: --coverage cannot be combined with --workers>1")
		return 2
	}
	if err := cov.prepare(); err != nil {
		failf("test: --coverage: %v", err)
		return 2
	}
	var event func([]byte)
	if *verbose {
		event = func(raw []byte) {
			os.Stdout.Write(raw)
			os.Stdout.Write([]byte("\n"))
		}
	}
	// Each file's line goes out the moment that file ends, so a run measured in
	// minutes shows which files are still to come instead of staying silent
	// until the last one. --deterministic keeps the old buffered order: its
	// whole output is compared between runs (F8), and the order workers finish
	// in is not stable. One mutex, because the plain phase and every suite
	// worker emit on their own goroutine.
	stream := !c.deterministic
	var outMu sync.Mutex
	var writeErr error
	emit := func(res runner.TestResult) {
		b, err := json.Marshal(newTestLine(res))
		outMu.Lock()
		defer outMu.Unlock()
		if err != nil {
			if writeErr == nil {
				writeErr = err
			}
			return
		}
		if writeErr == nil {
			if _, werr := fmt.Fprintln(os.Stdout, string(b)); werr != nil {
				writeErr = werr
			}
		}
	}
	opts := runner.Options{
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
	}
	if stream {
		opts.OnResult = emit
	}
	rn := runner.New(opts)
	// A file that imports 'vitest' is run by the test runner: the host answers
	// 'vitest' itself and the driver reports every test. Everything else keeps
	// the plain path — run the file, read the exit.
	var plain []string
	isSuite := map[string]bool{}
	isDOM := map[string]bool{}
	// fileIndex is a file's place in files: the batch build names a file by
	// path, and a worker's result by that place.
	fileIndex := map[string]int{}
	// hostLib is the library an in-host DOM file runs against. A file marked
	// isDOM and absent from it runs in a browser page: --dom=browser and
	// --dom=always ask for that, and so does a project that declares no
	// environment — the import scan keeps the page it always had — or one that
	// names an environment only a page can give.
	hostLib := map[string]tests.DOMLookup{}
	for i, f := range files {
		fileIndex[f] = i
		raw, rerr := os.ReadFile(f)
		if rerr == nil && tests.HasVitestImport(raw) {
			isSuite[f] = true
			switch mode {
			case "always":
				isDOM[f] = true
			case "never":
			default:
				// auto, host, hybrid and browser: the docblock wins, then the
				// project's environment, then the file's own imports. They
				// differ in where such a file runs, never in whether it needs
				// a page.
				isDOM[f], _ = tests.NeedsDOMFor(raw, projectEnv)
			}
			if !isDOM[f] {
				continue
			}
			// host and hybrid have always given a page to the one library
			// those flags carry; auto reads the environment the file runs
			// under. browser and always name the same files as auto and send
			// every one of them to a real browser page.
			env := "happy-dom"
			if !inHostMode {
				env = tests.DOMEnvironment(raw, projectEnv)
			}
			if !tests.DOMRoute(mode, env) {
				continue
			}
			lib, lerr := domLibFor(env)
			if lerr != nil {
				failf("test: --dom=%s: %v", mode, lerr)
				return 2
			}
			hostLib[f] = lib
			continue
		}
		plain = append(plain, f)
	}

	start := time.Now()
	batchMS := int64(0)
	plainResults, testErr := rn.Test(plain)
	rn.Close()

	results := make([]runner.TestResult, 0, len(files))
	next := 0
	var browserPath string
	// A suite file's unit of work: its place in files, and the bundle the batch
	// build wrote for it — empty for a file that builds itself.
	type suiteJob struct {
		index   int
		bundled string
	}
	// jobs is the queue and the readiness order at once: an item is queued only
	// once its bundle exists, so a worker never waits on a build it could have
	// picked around. The buffer is every file, which is what lets the pass run at
	// its own speed instead of a worker's; a job is two words, so the queue is
	// not a copy of anything.
	jobs := make(chan suiteJob, len(files))
	// One esbuild pass for every suite file that declares no vi.mock: hundreds of
	// test files import the same components, and building that graph once instead
	// of once a file is most of a suite's wall time. A file with a mock keeps its
	// own build — the mock plugin answers a specifier by name for the whole build
	// (internal/bundle/mocks.go). AETOX_NO_BATCH=1 takes the old path, and a batch
	// that fails falls back to it.
	//
	// The pass is its own goroutine, and each chunk's files are queued the moment
	// that chunk is written: a suite used to pay the whole pass before its first
	// test started, and on the frontend corpus that pass was 163 s of a 371 s
	// wall (AETOX_TIMING=1, docs/specs/2026-12-14-proposal-parity-and-speed.md
	// §2.1). A file still gets the bundle it always got; only the wait moved.
	go func() {
		defer close(jobs)
		batchable := make([]string, 0, len(files))
		for _, f := range files {
			if !isSuite[f] {
				continue
			}
			raw, rerr := os.ReadFile(f)
			if rerr != nil || len(bundle.ScanMocks(raw)) > 0 {
				// A file the pass cannot build goes out first: the workers then
				// have something to run while the first chunk compiles. It builds
				// its own bundle in the worker that picks it up.
				jobs <- suiteJob{index: fileIndex[f]}
				continue
			}
			batchable = append(batchable, f)
		}
		if os.Getenv("AETOX_NO_BATCH") != "" || len(batchable) == 0 {
			for _, f := range batchable {
				jobs <- suiteJob{index: fileIndex[f]}
			}
			return
		}
		entries, eerr := tests.EntryFiles(cwd, batchable)
		if eerr != nil {
			for _, f := range batchable {
				jobs <- suiteJob{index: fileIndex[f]}
			}
			return
		}
		// Chunked on purpose: one pass over hundreds of entries held 11 GB,
		// because esbuild keeps every entry's graph until the build ends. The
		// chunk is the memory dial: measured on this machine, sixty-four
		// entries held 3.3 GB and sixteen held far less, while the svelte
		// cache still serves the next chunk its components.
		batchCache := bundle.NewTestSvelteCache(cwd, cwd, rtdPath)
		// The batch build is the one phase that holds a project's whole
		// graph: esbuild allocates for a living and Go is happy to keep
		// the heap it grew. A soft limit makes the collector work before
		// the resident set does, and costs time only while building.
		limit := 400
		if v := os.Getenv("AETOX_MEMLIMIT_MB"); v != "" {
			if n, cerr := strconv.Atoi(v); cerr == nil && n > 0 {
				limit = n
			}
		}
		// Restored when the pass ends, not when the run does: the suite hosts
		// that by then run beside this goroutine are separate processes, and
		// this limit is about the graph esbuild holds.
		prev := debug.SetMemoryLimit(int64(limit) << 20)
		defer debug.SetMemoryLimit(prev)
		// One directory per process: two runs in one project — a track
		// beside a track, or a person's own run — otherwise write their
		// entries into one folder, and an entry name derived from a path
		// is the same name for both.
		batchDir := filepath.Join(cwd, ".aetox-rt", "tmp", "tests-batch", strconv.Itoa(os.Getpid()))
		// Measured on the full corpus: sixteen entries a pass held 1053 MB
		// and eight held 531 MB, at the same wall clock — the build is
		// dominated by compiling components, not by the entry count.
		chunk := 8
		if v := os.Getenv("AETOX_BATCH_CHUNK"); v != "" {
			if n, cerr := strconv.Atoi(v); cerr == nil && n > 0 {
				chunk = n
			}
		}
		buildStart := time.Now()
		for first := 0; first < len(entries); first += chunk {
			last := first + chunk
			if last > len(entries) {
				last = len(entries)
			}
			built, berr := bundle.BuildEntries(bundle.Options{Root: cwd, Store: cwd, Rtd: rtdPath, Cache: batchCache}, entries[first:last], batchDir)
			if berr != nil {
				if *verbose {
					fmt.Fprintf(os.Stderr, "batch build: %v\n", berr)
				}
				// From this chunk on the files build themselves: the run still
				// gets every file, at the price the old path paid for it.
				for i := first; i < len(entries); i++ {
					jobs <- suiteJob{index: fileIndex[batchable[i]]}
				}
				break
			}
			for i := first; i < last; i++ {
				jobs <- suiteJob{index: fileIndex[batchable[i]], bundled: built[entries[i]]}
			}
			// esbuild's graph and the compiled components of the chunk just
			// built are garbage the moment the files are written; dropping them
			// here keeps the process's high-water mark at one chunk instead of
			// the sum of every chunk.
			batchCache.Trim()
			runtime.GC()
		}
		batchMS = time.Since(buildStart).Milliseconds()
	}()
	// Suite files run across --workers pools: every worker owns one host and, for
	// DOM files, one browser page, so a file waits only on that worker's own
	// previous file. Node runs test files in child processes up to
	// availableParallelism()-1 (`lib/internal/test_runner/test.js`) and vitest in
	// worker_threads; a suite of 581 files at 0.9 s a file one at a time is the
	// whole wall clock.
	// One browser for the whole run, a page per worker: every page is its own
	// realm, and a browser per worker cost five gigabytes for eight of them.
	// A browser is started only when some file will actually be sent to one:
	// --dom=host has no page anywhere, and that is the whole point of it.
	needsBrowser := false
	for _, f := range files {
		if _, inHost := hostLib[f]; isDOM[f] && !inHost {
			needsBrowser = true
			break
		}
	}
	var sharedBrowser *browser.Browser
	for _, f := range files {
		if isDOM[f] && needsBrowser {
			if b, berr := browser.Start(); berr == nil {
				sharedBrowser = b
			} else {
				fmt.Fprintf(os.Stderr, "test: %v\n", berr)
			}
			break
		}
	}
	resultsByIndex := make([]runner.TestResult, len(files))
	// The plain files already ran, in files order, and their results are the
	// only ones no worker produces.
	for i, f := range files {
		if !isSuite[f] {
			resultsByIndex[i] = plainResults[next]
			next++
		}
	}
	var mu sync.Mutex
	suiteHosts := 0
	// suitePeak is the highest resident set any worker's suite host reached. The
	// CLI's own runner only sees the host it started for plain files; a run whose
	// files all import vitest starts its hosts here, and its peak used to be the
	// zero the sampler never wrote.
	var suitePeak int64
	loopFrom := time.Now()
	var wg sync.WaitGroup
	workers := c.workers
	if workers < 1 {
		workers = 1
	}
	if workers > len(files) {
		workers = len(files)
	}
	// A suite file gets the suite's heap, which is larger than a plain run's:
	// --max-heap is 64 MB for a script, and a test file that renders a page is
	// not one. An explicit --max-heap is still the caller's to raise or lower.
	suiteHeap := int64(0)
	fs.Visit(func(f *flag.Flag) {
		if f.Name == "max-heap" {
			suiteHeap = c.heapMB
		}
	})
	for w := 0; w < workers; w++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			// suites holds this worker's hosts, one per DOM library: the DOM is
			// chosen per job, not per host, and the library is part of the job.
			// The key is the library's specifier, "" for a host that gives no
			// page, so a project with one environment still pays for one host.
			var suites map[string]*tests.Suite
			// page, not dom: the --dom flag is this function's own name for the
			// route, and two meanings behind one name is how a run reads wrong.
			var page *browser.Runner
			defer func() {
				for _, s := range suites {
					s.Close()
					// The last sample lands in the peak when the host is closed, so
					// the number is read after Close and not before it.
					mu.Lock()
					if p := s.PeakRSSMB(); p > suitePeak {
						suitePeak = p
					}
					mu.Unlock()
				}
				if page != nil {
					page.Close()
				}
			}()
			// suiteFor is this worker's host for one library, started on first
			// use. A node-environment file in a DOM run still gets no DOM,
			// because its library is the empty one.
			suiteFor := func(lib tests.DOMLookup) (*tests.Suite, error) {
				if s, ok := suites[lib.Spec]; ok {
					return s, nil
				}
				s, serr := tests.NewSuiteWith(tests.SuiteOptions{
					RtdPath: rtdPath, Root: cwd, Timeout: c.timeout,
					Dom: lib.Spec, DomRoot: lib.Root, HeapMB: suiteHeap,
				})
				if serr != nil {
					return nil, serr
				}
				if suites == nil {
					suites = map[string]*tests.Suite{}
				}
				suites[lib.Spec] = s
				return s, nil
			}
			runHost := func(f string, needDOM bool, lib tests.DOMLookup, bundled string) (tests.Report, error) {
				s, serr := suiteFor(lib)
				if serr != nil {
					return tests.Report{}, serr
				}
				if bundled != "" {
					return s.RunBundledDOM(f, bundled, needDOM)
				}
				return s.RunFileDOM(f, needDOM)
			}
			runBrowser := func(f, bundled string) (tests.Report, error) {
				if page == nil {
					var derr error
					page, derr = browser.NewRunner(browser.Options{Root: cwd, Rtd: rtdPath, Shared: sharedBrowser})
					if derr != nil {
						return tests.Report{}, derr
					}
					mu.Lock()
					if browserPath == "" {
						browserPath = page.Browser()
					}
					mu.Unlock()
				}
				var raw json.RawMessage
				var berr error
				if bundled != "" {
					raw, berr = page.RunBundled(f, bundled)
				} else {
					raw, berr = page.RunFile(f)
				}
				var rep tests.Report
				if berr == nil {
					berr = json.Unmarshal(raw, &rep)
				}
				return rep, berr
			}
			for job := range jobs {
				i := job.index
				f := files[i]
				var rep tests.Report
				var err error
				via := ""
				lib, inHost := hostLib[f]
				switch {
				case isDOM[f] && inHost:
					rep, err = runHost(f, true, lib, job.bundled)
					via = "host"
					if mode == "hybrid" {
						// A file the host's DOM could not carry gets back the
						// page it would have had — that file only. The result
						// says which route it took, so a run can be read as
						// exactly the list of files that needed a browser.
						if !reportResult(f, rep, err).OK {
							rep, err = runBrowser(f, job.bundled)
							via = "browser"
						}
					}
				case isDOM[f]:
					rep, err = runBrowser(f, job.bundled)
					via = "browser"
				default:
					rep, err = runHost(f, false, tests.DOMLookup{}, job.bundled)
				}
				res := reportResult(f, rep, err)
				res.Via = via
				resultsByIndex[i] = res
				if stream {
					emit(res)
				}
			}
			if suites != nil {
				mu.Lock()
				for _, s := range suites {
					suiteHosts += s.Hosts()
				}
				mu.Unlock()
			}
		}()
	}
	wg.Wait()
	if sharedBrowser != nil {
		sharedBrowser.Kill()
	}
	results = append(results, resultsByIndex...)
	wall := time.Since(start).Milliseconds()
	if os.Getenv("AETOX_TIMING") != "" {
		// build and loop overlap now: wall is the number the gate reads, and
		// these two say how long each phase was, not how much of wall it
		// owned.
		fmt.Fprintf(os.Stderr, "timing test-batch build=%d ms loop=%d ms wall=%d ms\n", batchMS, time.Since(loopFrom).Milliseconds(), wall)
	}
	hosts := rn.Hosts() + suiteHosts
	peakHost := rn.PeakRSSMB()
	if suitePeak > peakHost {
		peakHost = suitePeak
	}

	var passed, failed, timeouts, killed, internal int
	for _, res := range results {
		// Under --deterministic nothing was streamed: the whole output is
		// compared between runs, so it is written here in file order.
		if !stream {
			b, err := json.Marshal(newTestLine(res))
			if err != nil {
				failf("test: %v", err)
				return 2
			}
			fmt.Fprintln(os.Stdout, string(b))
		}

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

	if writeErr != nil {
		failf("test: %v", writeErr)
		return 2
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
		// Dom is the library an in-host page was built from, name@version, so
		// a run says what its DOM actually was instead of leaving it to the
		// flag and the tree it happened to find.
		Dom     string `json:"dom,omitempty"`
		Runtime string `json:"runtime"`
	}{
		V: protocolV, Ev: "report",
		Total: len(results), Passed: passed, Failed: failed,
		Timeouts: timeouts, Killed: killed, Hosts: hosts,
		PeakRSSMB: peakHost, Mechanism: mechanism, WallMS: wall,
		Workers: c.workers, Internal: internal, Kills: rn.Kills(),
		MaxRSSMB: c.maxRSSMB, RunnerPeak: rn.SelfPeakRSSMB(),
		Execution: executionMode(c.workers),
		Browser:   browserPath,
		Dom:       domRunTag(files, hostLib),
		Runtime:   runtimeTag(),
	}
	b, err := json.Marshal(rep)
	if err != nil {
		failf("test: %v", err)
		return 2
	}
	fmt.Fprintln(os.Stdout, string(b))

	if err := cov.verify(); err != nil {
		failf("test: %v", err)
		return 2
	}
	if testErr != nil {
		failf("test: %v", testErr)
		return 2
	}
	if passed != len(results) {
		return 1
	}
	return 0
}

// domTag is one library's answer for the report: name@version, or empty for a
// host that gives no page.
func domTag(lib tests.DOMLookup) string {
	if lib.Name == "" {
		return ""
	}
	if lib.Version == "" {
		return lib.Name
	}
	return lib.Name + "@" + lib.Version
}

// domRunTag is the report's answer for which DOM a run used: every distinct
// library the run's in-host files were built from, name@version, or empty for a
// run with no in-host page. More than one is possible when a file's own
// docblock names another environment than the project's.
func domRunTag(files []string, hostLib map[string]tests.DOMLookup) string {
	var tags []string
	seen := map[string]bool{}
	for _, f := range files {
		lib, ok := hostLib[f]
		if !ok {
			continue
		}
		t := domTag(lib)
		if t == "" || seen[t] {
			continue
		}
		seen[t] = true
		tags = append(tags, t)
	}
	return strings.Join(tags, ",")
}

// reportResult folds what a test file's report said into one result line: a
// run that could not happen, a load that failed, the first test that failed, or
// the pass — in that order, because only the first is the reason.
func reportResult(file string, rep tests.Report, err error) runner.TestResult {
	// The skipped count is carried through whatever the file's verdict was: a
	// file can fail one test and skip another, and the line says both.
	res := runner.TestResult{File: file, Skipped: rep.Skipped}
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

// installResult is the one line `install` always prints.
type installResult struct {
	V          int             `json:"v"`
	Ev         string          `json:"ev"`
	OK         bool            `json:"ok"`
	Frozen     bool            `json:"frozen"`
	Lock       string          `json:"lock,omitempty"`
	Packages   int             `json:"packages"`
	Skipped    int             `json:"skipped"`
	Files      int             `json:"files"`
	Dirs       int             `json:"dirs"`
	Bins       int             `json:"bins"`
	Links      int             `json:"hardlinks"`
	Copies     int             `json:"copies"`
	Linked     int             `json:"linked"`
	Workspaces int             `json:"workspaces"`
	Scripts    int             `json:"scripts"`
	ScriptsErr int             `json:"scripts_failed"`
	ScriptRuns []pkg.ScriptRun `json:"script_runs,omitempty"`
	// ScriptsRan and ScriptsSkipped are the packages whose lifecycle scripts
	// ran because --allow-scripts named them, and those left unrun because it
	// did not. Both are always on the line: an install says what it did not do.
	ScriptsRan     []string `json:"scripts_ran"`
	ScriptsSkipped []string `json:"scripts_skipped"`
	Bytes          int64    `json:"bytes"`
	Tarballs       int      `json:"tarballs"`
	Registry       int      `json:"registry_requests"`
	Reval          int      `json:"revalidated"`
	Cached         int      `json:"packuments_cached"`
	MS             int64    `json:"ms"`
	Error          string   `json:"error,omitempty"`
	Runtime        string   `json:"runtime"`
}

// cmdInstall installs a project's dependencies the way `npm ci` does, without
// npm: resolve package.json against the registry (or take the lockfile exactly
// as written, with --frozen), fetch every tarball once into the store's content
// directory, hardlink node_modules out of it, link the project's workspaces and
// file: directories in place, and run the install scripts of the packages
// --allow-scripts names. A package it does not name keeps its scripts unrun and
// is reported as skipped: an agent installing from a registry must not thereby
// execute that registry's code on the machine.
func cmdInstall(args []string) int {
	for _, a := range args {
		if a == "--help" || a == "-h" {
			usage(os.Stdout)
			return 0
		}
	}
	fs := newFlagSet("install")
	frozen := fs.Bool("frozen", false, "install exactly what the lockfile records, and refuse a package.json it does not cover")
	lockFile := fs.String("lock", "", "lockfile to install (default: aetox-packages.lock.json, else package-lock.json)")
	store := fs.String("store", "", "project whose store holds the packages (default: this project)")
	refresh := fs.Bool("refresh", false, "refetch packuments and tarballs even when the store has them")
	verbose := fs.Bool("verbose", false, "also report each fetch and skip on stderr")
	allowScripts := fs.String("allow-scripts", "", "run the lifecycle scripts of these packages (comma-separated exact names, or * for every one); none run without it")
	ignoreScripts := fs.Bool("ignore-scripts", false, "run no lifecycle scripts at all, which is the default (npm's flag, kept accepted)")
	scriptTimeout := fs.String("script-timeout", "300s", "how long one lifecycle script may take before it is killed")
	if err := fs.Parse(args); err != nil {
		failf("install: %v", err)
		return 2
	}
	allow, allowAll, err := parseAllowScripts(*allowScripts)
	if err != nil {
		failf("install: --allow-scripts: %v", err)
		return 2
	}
	if *ignoreScripts && *allowScripts != "" {
		fmt.Fprintln(os.Stderr, "aetox-rt install: --ignore-scripts wins over --allow-scripts: no lifecycle script will run")
	}
	scriptDeadline, err := units.Duration(*scriptTimeout)
	if err != nil {
		failf("install: --script-timeout: %v", err)
		return 2
	}
	if fs.NArg() != 0 {
		failf("install: unexpected argument %q", fs.Arg(0))
		return 2
	}
	cwd, err := os.Getwd()
	if err != nil {
		failf("install: %v", err)
		return 2
	}
	start := time.Now()
	manifest, err := pkg.ReadManifest(filepath.Join(cwd, "package.json"))
	if err != nil {
		failf("install: %v", err)
		return 2
	}
	patterns, err := manifest.WorkspacePatterns()
	if err != nil {
		failf("install: %v", err)
		return 2
	}
	workspaces, err := pkg.ExpandWorkspaces(cwd, patterns)
	if err != nil {
		failf("install: %v", err)
		return 2
	}
	storeRoot := cwd
	if *store != "" {
		if storeRoot, err = filepath.Abs(*store); err != nil {
			failf("install: %v", err)
			return 2
		}
	}
	st := npmfetch.OpenStore(storeRoot)
	st.Refresh = *refresh
	fetcher := &npmfetch.Fetcher{Store: st}
	client := pkg.NewClient(st.Root, "")
	client.Refresh = *refresh

	lockPath, lf, err := installLock(cwd, *lockFile, *frozen, manifest, workspaces, client)
	if err != nil {
		failf("install: %v", err)
		printInstall(installResult{V: protocolV, Ev: "install.result", Frozen: *frozen, Error: err.Error(), MS: time.Since(start).Milliseconds(), Runtime: runtimeTag()})
		return 1
	}
	logf := func(format string, a ...any) {
		if *verbose {
			failf("install: "+format, a...)
		}
	}
	res, err := pkg.Link(lf, fetcher, pkg.LinkOptions{
		Root:     cwd,
		Platform: pkg.CurrentPlatform(),
		Log:      logf,
		// The report line is printed once, after the scripts, so it carries
		// what this install decided about them as well as what it spent.
		SkipReport: true,
	})
	tarballs, _ := fetcher.Stats()
	line := installResult{
		V: protocolV, Ev: "install.result", OK: err == nil, Frozen: *frozen,
		Lock:     filepath.ToSlash(lockPath),
		Packages: res.Packages, Skipped: res.Skipped,
		Files: res.Files, Dirs: res.Dirs, Bins: res.Bins,
		Links: res.Hardlinks, Copies: res.Copies, Linked: res.Links,
		Workspaces: len(workspaces), Bytes: res.Bytes,
		Tarballs: tarballs, Registry: client.Requests,
		Reval: client.Revalidated, Cached: client.Hits,
		MS: time.Since(start).Milliseconds(), Runtime: runtimeTag(),
	}
	if err != nil {
		line.Error = err.Error()
		printInstall(line)
		failf("install: %v", err)
		return 1
	}
	rep, scriptErr := pkg.RunScripts(lf, pkg.ScriptOptions{
		Root:     cwd,
		Timeout:  scriptDeadline,
		Allow:    allow,
		AllowAll: allowAll,
		Ignore:   *ignoreScripts,
		Log:      logf,
		Stderr:   os.Stderr,
		Verbose:  *verbose,
	})
	for _, run := range rep.Ran {
		if !run.OK {
			line.ScriptsErr++
		}
	}
	line.Scripts = len(rep.Ran)
	line.ScriptRuns = rep.Ran
	line.ScriptsRan = rep.RanIDs()
	line.ScriptsSkipped = rep.SkippedIDs()
	report.SetScripts(line.ScriptsRan, line.ScriptsSkipped)
	if scriptErr != nil {
		line.OK = false
		line.Error = scriptErr.Error()
		line.MS = time.Since(start).Milliseconds()
		printInstall(line)
		report.WriteIfEnabled(os.Stdout)
		failf("install: %v", scriptErr)
		return 1
	}
	line.MS = time.Since(start).Milliseconds()
	printInstall(line)
	if s := skippedLine(rep, *ignoreScripts); s != "" {
		fmt.Fprintln(os.Stdout, s)
	}
	report.WriteIfEnabled(os.Stdout)
	fmt.Fprintf(os.Stderr, "aetox-rt install: %d packages, %d files linked from the store, %d linked directories, %d scripts%s in %dms (%d tarballs, %d registry requests)\n",
		res.Packages, res.Files, res.Links, len(rep.Ran), skippedNote(len(rep.Skipped)), line.MS, tarballs, client.Requests)
	return 0
}

// parseAllowScripts reads --allow-scripts: a comma-separated list of package
// names, matched exactly and case for case, or `*` on its own for every package.
// A name that is empty is a mistake worth refusing rather than a package that
// silently never matches.
func parseAllowScripts(s string) (names []string, all bool, err error) {
	if strings.TrimSpace(s) == "" {
		return nil, false, nil
	}
	parts := strings.Split(s, ",")
	for _, part := range parts {
		name := strings.TrimSpace(part)
		if name == "" {
			return nil, false, fmt.Errorf("%q names no package", s)
		}
		if name == "*" {
			if len(parts) != 1 {
				return nil, false, fmt.Errorf("* runs every package's scripts and cannot be combined with a name")
			}
			return nil, true, nil
		}
		names = append(names, name)
	}
	return names, false, nil
}

// skippedLine is the one line a run says when lifecycle scripts were left
// unrun: every package, with the events it declared, so a tree that cannot
// build itself is not a mystery. It is empty when nothing was skipped.
func skippedLine(rep pkg.ScriptReport, ignored bool) string {
	if len(rep.Skipped) == 0 {
		return ""
	}
	parts := make([]string, 0, len(rep.Skipped))
	for _, s := range rep.Skipped {
		parts = append(parts, fmt.Sprintf("%s (%s)", s.ID(), strings.Join(s.Scripts, ", ")))
	}
	cause := "not named by --allow-scripts; name a package, or *, to run them"
	if ignored {
		cause = "--ignore-scripts was given, which is the default"
	}
	return fmt.Sprintf("aetox-rt install: no lifecycle scripts run for %s — %s", strings.Join(parts, ", "), cause)
}

// skippedNote annotates the closing summary with how many packages kept their
// scripts unrun, so "0 scripts" is not mistaken for "nothing to do".
func skippedNote(n int) string {
	switch n {
	case 0:
		return ""
	case 1:
		return " (1 package skipped)"
	}
	return fmt.Sprintf(" (%d packages skipped)", n)
}

// installLock produces the lockfile install will link.
//
// A lockfile named on the command line is installed as written, provided it
// still covers package.json — an out-of-sync lock is nobody's intent. --frozen
// means the same and additionally requires that one exists. Without either, a
// lockfile of ours that still covers package.json is reused rather than
// resolved again, which is what `npm install` does with a satisfied lock; a
// project with neither is resolved from the registry and written down.
func installLock(cwd, flag string, frozen bool, m *pkg.Manifest, ws []pkg.Workspace, client *pkg.Client) (string, *pkg.Lockfile, error) {
	if flag != "" {
		lf, err := pkg.ReadLockfile(flag)
		if err != nil {
			return "", nil, err
		}
		if err := lf.CheckSync(m, ws...); err != nil {
			return "", nil, err
		}
		return flag, lf, nil
	}
	if frozen {
		path := ""
		for _, name := range []string{pkg.LockFileName, pkg.NpmLockFileName} {
			if _, err := os.Stat(filepath.Join(cwd, name)); err == nil {
				path = filepath.Join(cwd, name)
				break
			}
		}
		if path == "" {
			return "", nil, fmt.Errorf("--frozen wants a lockfile, and there is neither %s nor %s", pkg.LockFileName, pkg.NpmLockFileName)
		}
		lf, err := pkg.ReadLockfile(path)
		if err != nil {
			return "", nil, err
		}
		if err := lf.CheckSync(m, ws...); err != nil {
			return "", nil, err
		}
		return path, lf, nil
	}
	own := filepath.Join(cwd, pkg.LockFileName)
	if _, err := os.Stat(own); err == nil {
		if lf, err := pkg.ReadLockfile(own); err == nil && lf.CheckSync(m, ws...) == nil {
			return own, lf, nil
		}
	}
	ov, err := pkg.ParseOverrides(m)
	if err != nil {
		return "", nil, err
	}
	tree := pkg.NewTree(m, pkg.NewResolver(client, ov))
	tree.Root = cwd
	if err := tree.Build(); err != nil {
		return "", nil, err
	}
	lf := pkg.FromTree(tree)
	if err := pkg.WriteLockfile(own, lf); err != nil {
		return "", nil, err
	}
	return own, lf, nil
}

func printInstall(r installResult) {
	b, err := json.Marshal(r)
	if err != nil {
		failf("install: %v", err)
		return
	}
	fmt.Fprintln(os.Stdout, string(b))
}
