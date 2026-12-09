package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/nodesuite"
)

// suiteVersion is the Node tag the checkout is at; written into every floor
// and report so a number can never be quoted without it.
const defaultRuntimes = "node,aetox,bun,deno"

func fileSHA256(path string) (string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:]), nil
}

// cmdBaseline is the T4 producer: it runs node first, turns node's own
// failures into env exclusions, and then runs every runtime over the one
// included set that is left. Same set, same runner, same working directory.
func cmdBaseline(args []string) error {
	var c common
	var runtimes string
	fs := flag.NewFlagSet("baseline", flag.ExitOnError)
	c.register(fs)
	fs.StringVar(&runtimes, "runtimes", defaultRuntimes, "comma-separated runtimes to run")
	if err := fs.Parse(args); err != nil {
		return err
	}
	want := map[string]bool{}
	for _, r := range strings.Split(runtimes, ",") {
		r = strings.TrimSpace(r)
		if r != "" {
			want[r] = true
		}
	}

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

	nodeSpec, err := c.spec("node")
	if err != nil {
		return err
	}
	staticIncluded, staticExcluded := selectSet(prep, f, nil, "node")
	c.logf("static pass: %d in the candidate set, %d excluded (platform-skip / requires-internals)",
		len(staticIncluded), len(staticExcluded))

	envExcl := map[string]string{}
	nodeRows := []nodesuite.Row{}
	if want["node"] {
		// --- node: the reference run, and the sanity gate ------------------
		start := time.Now()
		rows := nodesuite.Run(context.Background(), nodesuite.RunConfig{
			Spec: nodeSpec, Suite: suite, Tests: staticIncluded, Excluded: staticExcluded,
			Concurrency: c.conc(), Timeout: c.timeout, Logf: c.logf,
		})
		nodeElapsed := time.Since(start)
		c.logf("node: %.1f s for %d tests", nodeElapsed.Seconds(), len(staticIncluded))

		envExcl = deriveEnv(rows)
		nodeRows = retagEnv(rows, envExcl)
		if err := writeJSONL(c.out, "node", nodeRows); err != nil {
			return err
		}
		if err := writeEnv(c.out, envExcl); err != nil {
			return err
		}
		// The sanity gate is measured against the candidate set, before node's
		// own failures are turned into env exclusions. Measured after, node is
		// 100% by construction and the gate would prove nothing.
		rawTot := nodesuite.Totals(nodesuite.Summarize(rows))
		candidate := float64(rawTot.Pass) / float64(max(len(staticIncluded), 1))
		c.logf("node: %d/%d of the candidate set (%0.1f%%), %d become env exclusions",
			rawTot.Pass, len(staticIncluded), 100*candidate, rawTot.Fail)
		if candidate < 0.95 {
			c.logf("SANITY GATE FAILED: node passed only %.1f%% of the candidate set — the runner is wrong, not the numbers", 100*candidate)
		}
		byModule := nodesuite.Summarize(nodeRows)
		tot := nodesuite.Totals(byModule)
		c.logf("node: %d/%d in the included set (%s)", tot.Pass, tot.Total, tot.Percent())
		_ = writeModuleMarkdown(c.out, "node", byModule, nodeElapsed, c.conc())
	}

	included := make([]nodesuite.Test, 0, len(staticIncluded))
	for _, t := range staticIncluded {
		if _, ok := envExcl[t.Name]; !ok {
			included = append(included, t)
		}
	}
	if c.emitIncluded != "" {
		if err := writeNames(c.emitIncluded, included); err != nil {
			return err
		}
	}

	// The floor is aetox's, so it is written from aetox's run and from no
	// other: the last runtime to run would otherwise overwrite it.
	floorPath := c.emitFloor
	for _, name := range []string{"aetox", "bun", "deno"} {
		if !want[name] {
			continue
		}
		c.emitFloor = ""
		if name == "aetox" {
			c.emitFloor = floorPath
		}
		spec, err := c.spec(name)
		if err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
		if err := runOne(context.Background(), &c, spec, envExcl); err != nil {
			return err
		}
	}
	return nil
}

// deriveEnv is X4: a test that fails on node itself on this machine is not a
// compatibility claim about anybody else, so it leaves every runtime's set.
func deriveEnv(rows []nodesuite.Row) map[string]string {
	out := map[string]string{}
	for _, r := range rows {
		if r.Status == nodesuite.StatusPass || r.Status == nodesuite.StatusSkip {
			continue
		}
		why := fmt.Sprintf("node itself: exit %d", r.Exit)
		if r.Status == nodesuite.StatusTimeout {
			why = "node itself: timed out"
		}
		if r.Detail != "" {
			why += " · " + r.Detail
		}
		out[r.Test] = why
	}
	return out
}

// retagEnv rewrites node's own failing rows as excluded, so all four JSONLs
// have the same shape and the denominators agree.
func retagEnv(rows []nodesuite.Row, env map[string]string) []nodesuite.Row {
	out := make([]nodesuite.Row, len(rows))
	copy(out, rows)
	for i := range out {
		if why, ok := env[out[i].Test]; ok && out[i].Status != nodesuite.StatusPass {
			out[i].Status = nodesuite.StatusSkip
			out[i].Class = nodesuite.ClassEnv
			out[i].Reason = why
		}
	}
	return out
}

func writeJSONL(dir, name string, rows []nodesuite.Row) error {
	path, err := nodesuite.WriteJSONL(dir, name, rows)
	if err != nil {
		return err
	}
	fmt.Printf("%s: %d rows -> %s\n", name, len(rows), path)
	return nil
}

func writeEnv(dir string, env map[string]string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	doc := struct {
		Generated string            `json:"generated"`
		Excluded  map[string]string `json:"excluded"`
	}{time.Now().UTC().Format(time.RFC3339), env}
	data, err := json.MarshalIndent(doc, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dir, "env.json"), append(data, '\n'), 0o644)
}

func writeModuleMarkdown(dir, name string, byModule map[string]*nodesuite.Tally, elapsed time.Duration, conc int) error {
	tot := nodesuite.Totals(byModule)
	md := nodesuite.ModuleMarkdown(name, byModule, []string{
		fmt.Sprintf("run: %s · %d in the included set · %d pass · %s",
			time.Now().UTC().Format(time.RFC3339), tot.Total, tot.Pass, tot.Percent()),
		fmt.Sprintf("wall: %.1f s with concurrency %d (noisy if anything else is compiling)",
			elapsed.Seconds(), conc),
	})
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dir, name+".md"), []byte(md), 0o644)
}

// cmdFloor writes verify/node-suite-floor.json from a finished run: the set of
// tests the runtime passed, which the gate then refuses to let shrink.
//
// A test leaves that set only through --remove=NAME=REASON, and comes back only
// through --restore=NAME. The reason is written into the file beside the name
// (brief T3: "a test may leave the floor only with a reason string"), so a
// smaller floor is always a reviewed decision on the record rather than a
// number nobody can account for. Removals already in the destination file carry
// forward, which makes the same command safe to re-run.
func cmdFloor(args []string) error {
	var dir, runtimeName, out, binary string
	remove := map[string]string{}
	var removeOrder []string
	var restore []string
	fs := flag.NewFlagSet("floor", flag.ExitOnError)
	fs.StringVar(&dir, "dir", ".aetox-rt/node-suite", "directory holding <runtime>.jsonl")
	fs.StringVar(&runtimeName, "runtime", "aetox", "which run to take the floor from")
	fs.StringVar(&out, "out", filepath.Join("verify", "node-suite-floor.json"), "floor file to write")
	fs.StringVar(&binary, "binary", filepath.Join("bin", exeName("aetox-rt")), "the binary the run used")
	fs.Func("remove", "NAME=REASON: leave this test out of the floor; repeatable", func(v string) error {
		i := strings.IndexByte(v, '=')
		if i <= 0 {
			return fmt.Errorf("--remove wants NAME=REASON, got %q", v)
		}
		name := strings.TrimSpace(v[:i])
		reason := strings.TrimSpace(v[i+1:])
		if name == "" || reason == "" {
			return fmt.Errorf("--remove %q: both a test name and a reason are required", v)
		}
		if _, dup := remove[name]; dup {
			return fmt.Errorf("--remove %s given twice", name)
		}
		remove[name] = reason
		removeOrder = append(removeOrder, name)
		return nil
	})
	fs.Func("restore", "NAME: drop a recorded removal and put the test back in the floor; repeatable", func(v string) error {
		name := strings.TrimSpace(v)
		if name == "" {
			return fmt.Errorf("--restore wants a test name")
		}
		restore = append(restore, name)
		return nil
	})
	if err := fs.Parse(args); err != nil {
		return err
	}

	rows, err := nodesuite.ReadJSONL(filepath.Join(dir, runtimeName+".jsonl"))
	if err != nil {
		return err
	}
	var passing []string
	passed := map[string]bool{}
	tot := nodesuite.Totals(nodesuite.Summarize(rows))
	for _, r := range rows {
		if r.Status == nodesuite.StatusPass {
			passing = append(passing, r.Test)
			passed[r.Test] = true
		}
	}

	// What the floor this run replaces already knew. A name that is neither a
	// pass of this run nor a name either file already holds is a typo, and a
	// typo here would look exactly like a test that quietly stopped being
	// guarded, so it is refused rather than warned about.
	prev, err := readFloorFile(out)
	if err != nil {
		return err
	}
	known := map[string]bool{}
	for name := range passed {
		known[name] = true
	}
	removals := map[string]string{}
	if prev != nil {
		for _, name := range prev.Floor {
			known[name] = true
		}
		for name, reason := range prev.Removals {
			known[name] = true
			removals[name] = reason
		}
	}
	for _, name := range removeOrder {
		if !known[name] {
			return fmt.Errorf("--remove %s: not a pass of the %s run in %s and not in %s — check the name",
				name, runtimeName, dir, out)
		}
		if _, carried := removals[name]; carried {
			fmt.Printf("note: %s already carried a removal; its reason is replaced\n", name)
		}
		removals[name] = remove[name]
	}
	for _, name := range restore {
		if _, both := remove[name]; both {
			// Refusing rather than picking a winner: whichever order it was
			// applied in, the file would state the opposite of what was meant.
			return fmt.Errorf("--remove %s and --restore %s in the same call: they contradict", name, name)
		}
		if _, ok := removals[name]; !ok {
			return fmt.Errorf("--restore %s: no recorded removal to restore", name)
		}
		if !passed[name] {
			return fmt.Errorf("--restore %s: it did not pass this run, so it cannot go back into the floor", name)
		}
		delete(removals, name)
		fmt.Printf("restored: %s\n", name)
	}

	// Refusing to write a floor where one of the names is being removed and
	// restored in the same breath: whichever won would be a coin toss.
	if err := writeFloorFile(out, runtimeName, binary, passing, tot.Total, removals); err != nil {
		return err
	}
	return nil
}

// writeFloorFile emits the floor document and says what it did to the console.
func writeFloorFile(out, runtimeName, binary string, passing []string, included int, removals map[string]string) error {
	fl, err := emitFloor(out, runtimeName, binary, passing, included, removals)
	if err != nil {
		return err
	}
	fmt.Printf("floor: %d in the floor of %d in the included set (run passed %d, %d kept out by a reason) -> %s\n",
		fl.Passing, fl.Included, fl.Passed, len(removals), out)
	for _, name := range sortedKeys(removals) {
		fmt.Printf("  removed  %-42s %s\n", name, removals[name])
	}
	return nil
}

// emitFloor is the one place a floor document is built, so the run's pass count
// and the gate's set can never be written by two different rules.
func emitFloor(path, runtimeName, binary string, passing []string, included int, removals map[string]string) (Floor, error) {
	sort.Strings(passing)
	kept := make([]string, 0, len(passing))
	for _, name := range passing {
		if _, gone := removals[name]; gone {
			continue
		}
		kept = append(kept, name)
	}
	sha, _ := fileSHA256(binary)
	fl := Floor{
		Schema: 1, Suite: suiteVersion, Runtime: runtimeName,
		Generated: time.Now().UTC().Format(time.RFC3339),
		Binary:    binary, BinarySHA: sha,
		Included: included, Passing: len(kept), Passed: len(passing),
		Removals: removals,
		Floor:    kept,
	}
	data, err := json.MarshalIndent(fl, "", "  ")
	if err != nil {
		return fl, err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return fl, err
	}
	return fl, os.WriteFile(path, append(data, '\n'), 0o644)
}

// readFloorFile reads a floor document. A missing file returns (nil, nil): the
// first floor of a checkout is not an error.
func readFloorFile(path string) (*Floor, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, nil
		}
		return nil, err
	}
	var fl Floor
	if err := json.Unmarshal(data, &fl); err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return &fl, nil
}

func sortedKeys(m map[string]string) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}

// --- report ----------------------------------------------------------------

// cmdReport assembles the four-runtime comparison from the JSONLs a baseline
// run left behind. The cluster ranking is the deliverable Wave 3 works from.
func cmdReport(args []string) error {
	var dir, out, suiteTag, order string
	fs := flag.NewFlagSet("report", flag.ExitOnError)
	fs.StringVar(&dir, "dir", ".aetox-rt/node-suite", "directory of <runtime>.jsonl")
	fs.StringVar(&out, "out", "", "write the markdown here (default stdout)")
	fs.StringVar(&suiteTag, "suite-version", suiteVersion, "Node tag")
	fs.StringVar(&order, "runtimes", defaultRuntimes, "runtimes to report, in column order")
	if err := fs.Parse(args); err != nil {
		return err
	}
	names := []string{}
	for _, r := range strings.Split(order, ",") {
		if r = strings.TrimSpace(r); r != "" {
			names = append(names, r)
		}
	}

	runs := make([]runData, 0, len(names))
	for _, n := range names {
		rows, err := nodesuite.ReadJSONL(filepath.Join(dir, n+".jsonl"))
		if err != nil {
			if os.IsNotExist(err) {
				continue
			}
			return err
		}
		byModule := nodesuite.Summarize(rows)
		runs = append(runs, runData{n, rows, byModule, nodesuite.Totals(byModule)})
	}
	if len(runs) == 0 {
		return fmt.Errorf("no <runtime>.jsonl in %s", dir)
	}

	var b strings.Builder
	fmt.Fprintf(&b, "# Node suite — four runtimes on one included set\n\n")
	fmt.Fprintf(&b, "Node %s `test/parallel`, run by `cmd/aetox-nodesuite` with cwd = the Node checkout root.\n", suiteTag)
	fmt.Fprintf(&b, "Same runner, same included set, same working directory for every runtime; %d tests enumerated.\n\n", len(runs[0].rows))

	// totals
	b.WriteString("## Totals\n\n| runtime | in set | pass | fail | pass% | excluded |\n|---|---|---|---|---|---|\n")
	for _, r := range runs {
		fmt.Fprintf(&b, "| %s | %d | %d | %d | **%s** | %d |\n",
			r.name, r.tot.Total, r.tot.Pass, r.tot.Fail, r.tot.Percent(), r.tot.Skip)
	}
	b.WriteString("\n")

	// per module
	mods := moduleSet(runs)
	b.WriteString("## Per module\n\n| module | in set |")
	for _, r := range runs {
		fmt.Fprintf(&b, " %s |", r.name)
	}
	b.WriteString("\n|---|---|")
	for range runs {
		b.WriteString("---|")
	}
	b.WriteString("\n")
	for _, m := range mods {
		total := 0
		for _, r := range runs {
			if t, ok := r.byModule[m]; ok {
				total = t.Total
				break
			}
		}
		fmt.Fprintf(&b, "| %s | %d |", m, total)
		for _, r := range runs {
			t := r.byModule[m]
			if t == nil || t.Total == 0 {
				b.WriteString(" — |")
				continue
			}
			fmt.Fprintf(&b, " %d/%d (%s) |", t.Pass, t.Total, t.Percent())
		}
		b.WriteString("\n")
	}

	// clusters, for aetox
	aetox := findRun(runs, "aetox")
	if aetox != nil {
		clusters := nodesuite.Clusters(aetox.rows)
		flagBlocked := 0
		for _, cl := range clusters {
			flagBlocked += cl.Flagged
		}
		fmt.Fprintf(&b, "\n## aetox failure clusters — ranked by how many tests each one fails\n\n")
		fmt.Fprintf(&b, "%d failures in %d clusters. %d of the failures are a CLI-flag gap, kept in the table and marked.\n\n",
			aetox.tot.Fail, len(clusters), flagBlocked)
		b.WriteString("| # | tests | tests failed | modules | flag-blocked | cluster |\n|---|---|---|---|---|---|\n")
		for i, cl := range clusters {
			if i >= 40 {
				break
			}
			fmt.Fprintf(&b, "| %d | %d | %s | %d | %s | `%s` |\n",
				i+1, cl.Count, examples(cl), len(cl.Modules), yesNo(cl.Flagged, cl.Count), mdEscape(cl.Key))
		}
	}
	text := b.String()
	if out == "" {
		fmt.Print(text)
		return nil
	}
	if err := os.MkdirAll(filepath.Dir(out), 0o755); err != nil {
		return err
	}
	return os.WriteFile(out, []byte(text), 0o644)
}

// runData is one runtime's prepared comparison, used by cmdReport.
type runData struct {
	name     string
	rows     []nodesuite.Row
	byModule map[string]*nodesuite.Tally
	tot      nodesuite.Tally
}

func findRun(runs []runData, name string) *runData {
	for i := range runs {
		if runs[i].name == name {
			return &runs[i]
		}
	}
	return nil
}

func moduleSet(runs []runData) []string {
	seen := map[string]bool{}
	for _, r := range runs {
		for m := range r.byModule {
			seen[m] = true
		}
	}
	out := make([]string, 0, len(seen))
	for m := range seen {
		out = append(out, m)
	}
	sort.Strings(out)
	return out
}

func examples(cl nodesuite.Cluster) string {
	if len(cl.Examples) == 0 {
		return ""
	}
	return strings.Join(cl.Examples, "<br>")
}

func yesNo(part, whole int) string {
	if part == 0 {
		return "—"
	}
	return fmt.Sprintf("%d/%d", part, whole)
}

func mdEscape(s string) string {
	s = strings.ReplaceAll(s, "|", "\\|")
	return strings.ReplaceAll(s, "\n", " ")
}

func max(a, b int) int {
	if a > b {
		return a
	}
	return b
}
