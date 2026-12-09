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
func cmdFloor(args []string) error {
	var dir, runtimeName, out, binary string
	fs := flag.NewFlagSet("floor", flag.ExitOnError)
	fs.StringVar(&dir, "dir", ".aetox-rt/node-suite", "directory holding <runtime>.jsonl")
	fs.StringVar(&runtimeName, "runtime", "aetox", "which run to take the floor from")
	fs.StringVar(&out, "out", filepath.Join("verify", "node-suite-floor.json"), "floor file to write")
	fs.StringVar(&binary, "binary", filepath.Join("bin", exeName("aetox-rt")), "the binary the run used")
	if err := fs.Parse(args); err != nil {
		return err
	}
	rows, err := nodesuite.ReadJSONL(filepath.Join(dir, runtimeName+".jsonl"))
	if err != nil {
		return err
	}
	var passing []string
	tot := nodesuite.Totals(nodesuite.Summarize(rows))
	for _, r := range rows {
		if r.Status == nodesuite.StatusPass {
			passing = append(passing, r.Test)
		}
	}
	sort.Strings(passing)
	sha, _ := fileSHA256(binary)
	fl := Floor{
		Schema: 1, Suite: suiteVersion, Runtime: runtimeName,
		Generated: time.Now().UTC().Format(time.RFC3339),
		Binary:    binary, BinarySHA: sha,
		Included: tot.Total, Passing: len(passing),
		Floor: passing,
	}
	data, err := json.MarshalIndent(fl, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(out), 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(out, append(data, '\n'), 0o644); err != nil {
		return err
	}
	fmt.Printf("floor: %d of %d in the included set -> %s\n", len(passing), tot.Total, out)
	return nil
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
