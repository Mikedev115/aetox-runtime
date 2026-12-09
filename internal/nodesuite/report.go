package nodesuite

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
)

// WriteJSONL writes one row per test to <dir>/<runtime>.jsonl.
func WriteJSONL(dir, runtimeName string, rows []Row) (string, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	path := filepath.Join(dir, runtimeName+".jsonl")
	f, err := os.Create(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	w := bufio.NewWriter(f)
	enc := json.NewEncoder(w)
	for i := range rows {
		if err := enc.Encode(&rows[i]); err != nil {
			return path, err
		}
	}
	return path, w.Flush()
}

// ReadJSONL reads back a run's rows.
func ReadJSONL(path string) ([]Row, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	var rows []Row
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 0, 1<<20), 1<<22)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" {
			continue
		}
		var r Row
		if err := json.Unmarshal([]byte(line), &r); err != nil {
			return rows, fmt.Errorf("%s: %w", path, err)
		}
		rows = append(rows, r)
	}
	return rows, sc.Err()
}

// Tally is the per-module arithmetic of one runtime.
type Tally struct {
	Module  string
	Total   int // in the included set
	Pass    int
	Fail    int
	Timeout int
	Flagged int // failed rows that were statically predicted to be flag-blocked
	Skip    int // excluded before running (all classes)
}

// Summarize groups rows per module. Only rows that were in the included set
// count towards Total; excluded rows are counted in Skip.
func Summarize(rows []Row) map[string]*Tally {
	byModule := map[string]*Tally{}
	get := func(m string) *Tally {
		if t, ok := byModule[m]; ok {
			return t
		}
		t := &Tally{Module: m}
		byModule[m] = t
		return t
	}
	for _, r := range rows {
		t := get(r.Module)
		if r.Status == StatusSkip {
			t.Skip++
			continue
		}
		t.Total++
		switch r.Status {
		case StatusPass:
			t.Pass++
		case StatusTimeout:
			t.Timeout++
			t.Fail++
		default:
			t.Fail++
		}
		if r.Status != StatusPass && r.Class == ClassFlagUnsupported {
			t.Flagged++
		}
	}
	return byModule
}

// Totals sums the summary across modules.
func Totals(byModule map[string]*Tally) Tally {
	var t Tally
	for _, m := range byModule {
		t.Total += m.Total
		t.Pass += m.Pass
		t.Fail += m.Fail
		t.Timeout += m.Timeout
		t.Flagged += m.Flagged
		t.Skip += m.Skip
	}
	return t
}

// Percent renders pass/total the way the reports quote it.
func (t Tally) Percent() string {
	if t.Total == 0 {
		return "—"
	}
	return fmt.Sprintf("%.1f%%", 100*float64(t.Pass)/float64(t.Total))
}

// ModuleMarkdown is the per-module summary for one runtime.
func ModuleMarkdown(runtimeName string, byModule map[string]*Tally, extra []string) string {
	mods := make([]*Tally, 0, len(byModule))
	for _, m := range byModule {
		mods = append(mods, m)
	}
	sort.Slice(mods, func(i, j int) bool {
		if mods[i].Fail != mods[j].Fail {
			return mods[i].Fail > mods[j].Fail
		}
		return mods[i].Total > mods[j].Total
	})
	var b strings.Builder
	fmt.Fprintf(&b, "# Node suite — %s, per module\n\n", runtimeName)
	for _, line := range extra {
		fmt.Fprintf(&b, "%s\n", line)
	}
	if len(extra) > 0 {
		b.WriteString("\n")
	}
	b.WriteString("| module | in set | pass | fail | pass% | of which flag-blocked | excluded |\n")
	b.WriteString("|---|---|---|---|---|---|---|\n")
	tot := Totals(byModule)
	for _, m := range mods {
		fmt.Fprintf(&b, "| %s | %d | %d | %d | %s | %d | %d |\n",
			m.Module, m.Total, m.Pass, m.Fail, m.Percent(), m.Flagged, m.Skip)
	}
	fmt.Fprintf(&b, "| **total** | **%d** | **%d** | **%d** | **%s** | **%d** | **%d** |\n",
		tot.Total, tot.Pass, tot.Fail, tot.Percent(), tot.Flagged, tot.Skip)
	return b.String()
}

// --- failure clusters ------------------------------------------------------

// Cluster is a group of failures with one cause, ranked by how many tests it
// takes down. This is the report's most useful table: it is Wave 3's queue.
type Cluster struct {
	Key      string   // the normalised cause
	Code     string   // ERR_* or XxxError, when the output named one
	Count    int
	Flagged  int      // how many of them are CLI-flag gaps
	Modules  map[string]int
	Examples []string // up to 3 test names
}

// Clusters groups the failures of a run by error code / first output line.
// Rows that were excluded before running are not failures and are not counted.
func Clusters(rows []Row) []Cluster {
	byKey := map[string]*Cluster{}
	for _, r := range rows {
		if r.Status == StatusPass || r.Status == StatusSkip {
			continue
		}
		key := clusterKey(r)
		c, ok := byKey[key]
		if !ok {
			c = &Cluster{Key: key, Code: r.Code, Modules: map[string]int{}}
			byKey[key] = c
		}
		c.Count++
		if r.Class == ClassFlagUnsupported {
			c.Flagged++
		}
		c.Modules[r.Module]++
		if len(c.Examples) < 3 {
			c.Examples = append(c.Examples, r.Test)
		}
	}
	out := make([]Cluster, 0, len(byKey))
	for _, c := range byKey {
		out = append(out, *c)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Count != out[j].Count {
			return out[i].Count > out[j].Count
		}
		return out[i].Key < out[j].Key
	})
	return out
}

// clusterKey is the first output line, normalised. The error class alone is
// not enough: 3059 of aetox's failures are the same "ReferenceError", and
// grouping them under that one word would hide both the message that names the
// real cause and every cluster behind it. Code is the fallback for a row that
// captured no text at all.
func clusterKey(r Row) string {
	if r.Detail != "" {
		return NormalizeDetail(r.Detail)
	}
	if r.Code != "" {
		return r.Code
	}
	return "(no output, exit " + fmt.Sprint(r.Exit) + ")"
}

var (
	pathRe   = regexp.MustCompile(`(?:[A-Za-z]:\\|/)[^\s"':]+(?:\\[^\s"':]+)*`)
	lineCol  = regexp.MustCompile(`:\d+:\d+`)
	hexRe    = regexp.MustCompile(`0x[0-9a-fA-F]+`)
	portRe   = regexp.MustCompile(`127\.0\.0\.1:\d+`)
	tmpRe    = regexp.MustCompile(`[A-Za-z]:\\Users\\[^\\]+\\AppData\\Local\\Temp\\[^\s"']*`)
	numParen = regexp.MustCompile(`\(\d+\)`)
)

// NormalizeDetail makes two instances of one failure compare equal.
func NormalizeDetail(s string) string {
	s = tmpRe.ReplaceAllString(s, "<tmp>")
	s = pathRe.ReplaceAllString(s, "<path>")
	s = lineCol.ReplaceAllString(s, ":L:C")
	s = portRe.ReplaceAllString(s, "127.0.0.1:<port>")
	s = hexRe.ReplaceAllString(s, "0xADDR")
	s = numParen.ReplaceAllString(s, "(N)")
	return truncate(s, 240)
}

var (
	errCodeRe  = regexp.MustCompile(`\b(ERR_[A-Z0-9_]+)\b`)
	errNameRe  = regexp.MustCompile(`\b([A-Z][A-Za-z]*(?:Error|Exception))\b`)
	jsonErrRe  = regexp.MustCompile(`"ev"\s*:\s*"job\.error"`)
	jsonMsgRe  = regexp.MustCompile(`"message"\s*:\s*"((?:[^"\\]|\\.)*)"`)
	jsonCodeRe = regexp.MustCompile(`"code"\s*:\s*"([^"]+)"`)
)

// errorCode names the cause of a failure, if the output names one.
func errorCode(detail, stderr, stdout string) string {
	for _, s := range []string{detail, stderr, stdout} {
		if m := errCodeRe.FindStringSubmatch(s); m != nil {
			return m[1]
		}
	}
	if m := jsonCodeRe.FindStringSubmatch(stdout); m != nil && m[1] != "" && m[1] != "error" {
		return m[1]
	}
	for _, s := range []string{detail, stderr} {
		if m := errNameRe.FindStringSubmatch(s); m != nil {
			return m[1]
		}
	}
	if jsonErrRe.MatchString(stdout) {
		return "job.error"
	}
	return ""
}

// eventError pulls the message out of aetox's JSON event stream, which is what
// stdout carries until lane S makes program output raw.
func eventError(stdout string) string {
	if !jsonErrRe.MatchString(stdout) {
		return ""
	}
	for _, line := range strings.Split(stdout, "\n") {
		if !jsonErrRe.MatchString(line) {
			continue
		}
		if m := jsonMsgRe.FindStringSubmatch(line); m != nil {
			return unescape(m[1])
		}
	}
	return ""
}

func unescape(s string) string {
	r := strings.NewReplacer(`\"`, `"`, `\\`, `\`, `\n`, "\n", `\t`, "\t")
	return r.Replace(s)
}
