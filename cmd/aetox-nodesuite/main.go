// Command aetox-nodesuite runs Node's own test/parallel suite against one or
// more runtimes and reports what each one answers.
//
// It is lane T's instrument: the same runner, the same included set, the same
// working directory for every runtime, so the four numbers in
// docs/reports/2026-12-10-node-suite.md are comparable.
package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/nodesuite"
)

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintf(os.Stderr, "aetox-nodesuite: %v\n", err)
		os.Exit(1)
	}
}

func usage() {
	fmt.Fprint(os.Stderr, `aetox-nodesuite — Node's test/parallel as a compatibility instrument

  aetox-nodesuite discover --suite=DIR [--json]
  aetox-nodesuite run      --runtime=R --suite=DIR --out=DIR [flags]
  aetox-nodesuite baseline --suite=DIR --out=DIR [flags]
  aetox-nodesuite report   --dir=DIR [--suite-version=v22.23.2]
  aetox-nodesuite floor    --dir=DIR [--runtime=aetox] [--remove=NAME=REASON ...]

run flags:
  --only=GLOB           only tests whose name matches
  --concurrency=N       default cores/2
  --timeout=60s         per test
  --tests-from=FILE     run exactly the tests in FILE (a floor json)
  --exclude-from=FILE   json {"excluded":{name:reason}} decided by node
  --emit-included=FILE  write the included set to FILE
  --emit-floor=FILE     write this run's passing set as a floor json
  --node=PATH --aetox=PATH --bun=PATH --deno=PATH
`)
}

func run(args []string) error {
	if len(args) == 0 {
		usage()
		return fmt.Errorf("no command")
	}
	switch args[0] {
	case "discover":
		return cmdDiscover(args[1:])
	case "run":
		return cmdRun(args[1:])
	case "baseline":
		return cmdBaseline(args[1:])
	case "report":
		return cmdReport(args[1:])
	case "floor":
		return cmdFloor(args[1:])
	default:
		usage()
		return fmt.Errorf("unknown command %q", args[0])
	}
}

// --- shared flags ----------------------------------------------------------

type common struct {
	suite       string
	out         string
	only        string
	concurrency int
	timeout     time.Duration
	testsFrom   string
	excludeFrom string
	emitIncluded string
	emitFloor   string
	nodeBin     string
	aetoxBin    string
	bunBin      string
	denoBin     string
	quiet       bool
}

func (c *common) register(fs *flag.FlagSet) {
	fs.StringVar(&c.suite, "suite", ".aetox-rt/node-src", "Node checkout root")
	fs.StringVar(&c.out, "out", ".aetox-rt/node-suite", "output directory")
	fs.StringVar(&c.only, "only", "", "only tests whose name matches this glob")
	fs.IntVar(&c.concurrency, "concurrency", 0, "parallel tests (default cores/2)")
	fs.DurationVar(&c.timeout, "timeout", 60*time.Second, "per-test timeout")
	fs.StringVar(&c.testsFrom, "tests-from", "", "run exactly the tests listed in this floor json")
	fs.StringVar(&c.excludeFrom, "exclude-from", "", "env exclusions decided by node")
	fs.StringVar(&c.emitIncluded, "emit-included", "", "write the included set here")
	fs.StringVar(&c.emitFloor, "emit-floor", "", "write this run's passing set here")
	fs.StringVar(&c.nodeBin, "node", "node", "node binary")
	fs.StringVar(&c.aetoxBin, "aetox", filepath.Join("bin", exeName("aetox-rt")), "aetox-rt binary")
	fs.StringVar(&c.bunBin, "bun", filepath.Join(".tools", "bun", "bun-windows-x64", exeName("bun")), "bun binary")
	fs.StringVar(&c.denoBin, "deno", filepath.Join(".tools", "deno", exeName("deno")), "deno binary")
	fs.BoolVar(&c.quiet, "quiet", false, "no progress output")
}

func exeName(s string) string {
	if runtime.GOOS == "windows" {
		return s + ".exe"
	}
	return s
}

func (c *common) conc() int {
	if c.concurrency > 0 {
		return c.concurrency
	}
	n := runtime.NumCPU() / 2
	if n < 1 {
		n = 1
	}
	return n
}

func (c *common) logf(format string, args ...any) {
	if c.quiet {
		return
	}
	fmt.Fprintf(os.Stderr, format+"\n", args...)
}

type filter struct {
	only    string
	from    map[string]bool
	exclude map[string]string
}

func (c *common) filter() (*filter, error) {
	f := &filter{only: c.only, exclude: map[string]string{}}
	if c.testsFrom != "" {
		names, err := readNameList(c.testsFrom)
		if err != nil {
			return nil, err
		}
		f.from = map[string]bool{}
		for _, n := range names {
			f.from[n] = true
		}
	}
	if c.excludeFrom != "" {
		var doc struct {
			Excluded map[string]string `json:"excluded"`
		}
		data, err := os.ReadFile(c.excludeFrom)
		if err != nil {
			return nil, err
		}
		if err := json.Unmarshal(data, &doc); err != nil {
			return nil, fmt.Errorf("%s: %w", c.excludeFrom, err)
		}
		f.exclude = doc.Excluded
	}
	return f, nil
}

// readNameList accepts either a bare JSON array of names or a floor document
// with a "floor" array.
func readNameList(path string) ([]string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var arr []string
	if err := json.Unmarshal(data, &arr); err == nil {
		return arr, nil
	}
	var doc Floor
	if err := json.Unmarshal(data, &doc); err != nil {
		return nil, fmt.Errorf("%s: not a name list or a floor file: %w", path, err)
	}
	return doc.Floor, nil
}

// Floor is verify/node-suite-floor.json.
//
// Floor is what the gate enforces: the passing set with every removal taken
// out. Removals is the only way a name leaves it — test name to reason — so the
// file always says why it is smaller than the run it came from, and Passed keeps
// the run's own count beside it so the two cannot be confused.
type Floor struct {
	Schema    int               `json:"schema"`
	Suite     string            `json:"suite"`
	Runtime   string            `json:"runtime"`
	Generated string            `json:"generated"`
	Binary    string            `json:"binary,omitempty"`
	BinarySHA string            `json:"binary_sha256,omitempty"`
	Included  int               `json:"included"`
	Passing   int               `json:"passing"`
	Passed    int               `json:"passed,omitempty"`
	Removals  map[string]string `json:"removals,omitempty"`
	Floor     []string          `json:"floor"`
}

// --- discover --------------------------------------------------------------

func cmdDiscover(args []string) error {
	var c common
	fs := flag.NewFlagSet("discover", flag.ExitOnError)
	c.register(fs)
	asJSON := fs.Bool("json", false, "machine-readable output")
	_ = fs.Parse(args)

	suite, err := nodesuite.OpenSuite(c.suite)
	if err != nil {
		return err
	}
	tests, err := suite.Enumerate()
	if err != nil {
		return err
	}
	status, err := nodesuite.LoadStatus(suite.Root)
	if err != nil {
		return err
	}
	prep, err := nodesuite.Prepare(suite, tests, status)
	if err != nil {
		return err
	}
	byClass := map[string]int{}
	flags := map[string]int{}
	for _, p := range prep {
		byClass[orNone(p.Class)]++
		for _, f := range p.Test.Flags {
			// Node splits the header on whitespace, so a flag's value is its
			// own word (--require ./test/fixtures/x.js). Only words that look
			// like flags belong in the flag census.
			if !strings.HasPrefix(f, "-") {
				continue
			}
			name := f
			if i := strings.IndexByte(name, '='); i > 0 {
				name = name[:i]
			}
			flags[name]++
		}
	}
	names := make([]string, 0, len(flags))
	for f := range flags {
		names = append(names, f)
	}
	sort.Strings(names)

	if *asJSON {
		out := map[string]any{
			"root": suite.Root, "enumerated": len(tests),
			"classes": byClass, "flags": flags,
		}
		enc := json.NewEncoder(os.Stdout)
		enc.SetIndent("", "  ")
		return enc.Encode(out)
	}
	fmt.Printf("suite      %s\n", suite.Root)
	system, arch := nodesuite.Platform()
	fmt.Printf("platform   %s/%s\n", system, arch)
	fmt.Printf("enumerated %d\n", len(tests))
	keys := make([]string, 0, len(byClass))
	for k := range byClass {
		keys = append(keys, k)
	}
	sort.Slice(keys, func(i, j int) bool { return byClass[keys[i]] > byClass[keys[j]] })
	for _, k := range keys {
		fmt.Printf("  %-28s %d\n", k, byClass[k])
	}
	fmt.Printf("distinct // Flags: %d\n", len(names))
	for _, f := range names {
		fmt.Printf("  %5d  %s\n", flags[f], f)
	}
	return nil
}

func orNone(s string) string {
	if s == "" {
		return "(included)"
	}
	return s
}

// --- run -------------------------------------------------------------------

func cmdRun(args []string) error {
	var c common
	var runtimeName string
	fs := flag.NewFlagSet("run", flag.ExitOnError)
	c.register(fs)
	fs.StringVar(&runtimeName, "runtime", "", "node|aetox|bun|deno")
	_ = fs.Parse(args)
	if runtimeName == "" {
		return fmt.Errorf("--runtime is required")
	}
	spec, err := c.spec(runtimeName)
	if err != nil {
		return err
	}
	return runOne(context.Background(), &c, spec, nil)
}

func (c *common) spec(name string) (nodesuite.Spec, error) {
	var bin string
	switch name {
	case "node":
		bin = c.nodeBin
	case "aetox":
		bin = c.aetoxBin
	case "bun":
		bin = c.bunBin
	case "deno":
		bin = c.denoBin
	default:
		return nodesuite.Spec{}, fmt.Errorf("unknown runtime %q (want node|aetox|bun|deno)", name)
	}
	resolved, err := nodesuite.ResolveBin(bin)
	if err != nil {
		return nodesuite.Spec{}, fmt.Errorf("runtime %s: %w", name, err)
	}
	switch name {
	case "node":
		return nodesuite.NodeSpec(resolved), nil
	case "aetox":
		return nodesuite.AetoxSpec(resolved), nil
	case "bun":
		return nodesuite.BunSpec(resolved), nil
	default:
		return nodesuite.DenoSpec(resolved), nil
	}
}

// runOne is the single-runtime path used by both `run` and the gate.
func runOne(ctx context.Context, c *common, spec nodesuite.Spec, envExcl map[string]string) error {
	suite, err := nodesuite.OpenSuite(c.suite)
	if err != nil {
		return err
	}
	tests, err := suite.Enumerate()
	if err != nil {
		return err
	}
	status, err := nodesuite.LoadStatus(suite.Root)
	if err != nil {
		return err
	}
	prep, err := nodesuite.Prepare(suite, tests, status)
	if err != nil {
		return err
	}
	f, err := c.filter()
	if err != nil {
		return err
	}
	included, excluded := selectSet(prep, f, envExcl, spec.Name)
	if c.emitIncluded != "" {
		if err := writeNames(c.emitIncluded, included); err != nil {
			return err
		}
	}
	if len(included) == 0 {
		return fmt.Errorf("nothing to run: the filter left an empty included set")
	}

	c.logf("%s: %d in set, %d excluded, concurrency %d, timeout %s",
		spec.Name, len(included), len(excluded), c.conc(), c.timeout)
	start := time.Now()
	rows := nodesuite.Run(ctx, nodesuite.RunConfig{
		Spec: spec, Suite: suite, Tests: included, Excluded: excluded,
		Concurrency: c.conc(), Timeout: c.timeout, Logf: c.logf,
	})
	elapsed := time.Since(start)

	jsonl, err := nodesuite.WriteJSONL(c.out, spec.Name, rows)
	if err != nil {
		return err
	}
	byModule := nodesuite.Summarize(rows)
	tot := nodesuite.Totals(byModule)
	md := nodesuite.ModuleMarkdown(spec.Name, byModule, []string{
		fmt.Sprintf("run: %s · %d in the included set · %d pass · %s of the set",
			start.Format(time.RFC3339), tot.Total, tot.Pass, tot.Percent()),
		fmt.Sprintf("wall: %.1f s with concurrency %d (noisy if anything else is compiling)",
			elapsed.Seconds(), c.conc()),
	})
	mdPath := filepath.Join(c.out, spec.Name+".md")
	if err := os.MkdirAll(c.out, 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(mdPath, []byte(md), 0o644); err != nil {
		return err
	}
	if c.emitFloor != "" {
		if err := writeFloor(c.emitFloor, spec, rows, tot); err != nil {
			return err
		}
	}
	fmt.Printf("%s: %d/%d pass (%s), %d fail, %d excluded, %.1f s\n",
		spec.Name, tot.Pass, tot.Total, tot.Percent(), tot.Fail, tot.Skip, elapsed.Seconds())
	fmt.Printf("  jsonl %s\n  summary %s\n", jsonl, mdPath)
	if tot.Pass == 0 {
		return fmt.Errorf("%s passed nothing — the invocation is wrong, not the runtime", spec.Name)
	}
	return nil
}

// selectSet applies the filter, the static classification and node's env
// exclusions, and returns the one included set every runtime is measured on.
func selectSet(prep []nodesuite.Prepared, f *filter, envExcl map[string]string, runtimeName string) (included []nodesuite.Test, excluded []nodesuite.Row) {
	// A single-runtime run carries its env exclusions on the command line
	// (--exclude-from); a baseline run passes them in from node's own pass.
	if envExcl == nil {
		envExcl = f.exclude
	}
	for _, p := range prep {
		name := p.Test.Name
		if f.only != "" && !globMatch(f.only, name) {
			continue
		}
		if f.from != nil && !f.from[name] {
			continue
		}
		class, reason := p.Class, p.Reason
		if class == "" {
			if r, ok := envExcl[name]; ok {
				class, reason = nodesuite.ClassEnv, r
			}
		}
		if class == "" {
			included = append(included, p.Test)
			continue
		}
		excluded = append(excluded, nodesuite.Row{
			Runtime: runtimeName, Test: name, Module: p.Test.Module,
			Status: nodesuite.StatusSkip, Class: class, Reason: reason,
		})
	}
	return included, excluded
}

// globMatch is a plain * / ? match, case-insensitive on Windows paths but the
// names it sees are all lower-case anyway.
func globMatch(pattern, name string) bool {
	ok, err := filepath.Match(pattern, name)
	return err == nil && ok
}

func writeNames(path string, tests []nodesuite.Test) error {
	names := make([]string, len(tests))
	for i := range tests {
		names[i] = tests[i].Name
	}
	data, err := json.MarshalIndent(names, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(path, append(data, '\n'), 0o644)
}

func writeFloor(path string, spec nodesuite.Spec, rows []nodesuite.Row, tot nodesuite.Tally) error {
	var passing []string
	for _, r := range rows {
		if r.Status == nodesuite.StatusPass {
			passing = append(passing, r.Test)
		}
	}
	// A fresh floor inherits the removals already recorded in the file it is
	// about to replace. Without this, one `baseline --emit-floor` would quietly
	// put a test back that a reviewer deliberately took out.
	removals := map[string]string{}
	if prev, err := readFloorFile(path); err == nil && prev != nil {
		for name, reason := range prev.Removals {
			removals[name] = reason
		}
	}
	fl, err := emitFloor(path, spec.Name, spec.Bin, passing, tot.Total, removals)
	if err != nil {
		return err
	}
	fmt.Printf("\nfloor: %d of %d pass, %d in the floor after %d removal(s) -> %s\n",
		fl.Passed, fl.Included, fl.Passing, len(removals), path)
	return nil
}

var suiteVersion = "v22.23.2"
