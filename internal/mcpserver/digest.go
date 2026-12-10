package mcpserver

// The digest is the one text a model reads to know what happened: counts on the
// first line, the first failure in full, every other failure on one line, and —
// when the failure names a place — five source lines around it. That is
// docs/SPEC.md §3.3 ("first failure in full, the rest one line each") applied to
// every tool, which is docs/A1-TOOL-CONTRACT.md §6.

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

const (
	// digestWindow is how many source lines the digest shows either side of the
	// point: 2 there, the line itself, 2 after — five in all.
	digestWindow = 2
	// digestMaxOutput is how many lines of a program's own output the digest
	// carries before it says how many it dropped.
	digestMaxOutput = 200
	// digestMaxFailures is how many failures are worth naming one by one; past
	// it the digest says how many it did not list, so one broken file cannot
	// become a wall of stdout.
	digestMaxFailures = 40
)

// digestFailure is one thing that went wrong, named the way the tool names it.
type digestFailure struct {
	Name    string
	Message string
	Loc     *protocol.Loc
}

// digestSpec is what one digest is built from.
type digestSpec struct {
	// Summary is the first line, already formatted: the counts.
	Summary string
	// Output is what the program printed, before the failures (run_node).
	Output []string
	// Failures in the order they happened; the first one is expanded.
	Failures []digestFailure
	// Base resolves a relative Loc.File to the file on disk.
	Base string
}

// buildDigest renders one digest. Nothing in it is invented: a source window
// whose file cannot be read is left out, not guessed at.
func buildDigest(spec digestSpec) string {
	var b strings.Builder
	b.WriteString(spec.Summary)

	for _, line := range capLines(spec.Output, digestMaxOutput) {
		b.WriteByte('\n')
		b.WriteString(line)
	}

	fails := spec.Failures
	hidden := 0
	if len(fails) > digestMaxFailures {
		hidden = len(fails) - digestMaxFailures
		fails = fails[:digestMaxFailures]
	}
	for i, f := range fails {
		b.WriteByte('\n')
		b.WriteString(failureLine(f, i == 0))
		if i == 0 {
			if w := sourceWindow(f.Loc, spec.Base); w != "" {
				b.WriteByte('\n')
				b.WriteString(w)
			}
		}
	}
	if hidden > 0 {
		b.WriteString("\n(" + strconv.Itoa(hidden) + " more failures not listed)")
	}
	return b.String()
}

// failureLine is one failure as one line, or — for the first — with where it is
// so the source window below it makes sense.
func failureLine(f digestFailure, first bool) string {
	name := strings.TrimSpace(f.Name)
	msg := oneLine(f.Message)
	switch {
	case name == "":
		name = "failure"
	case msg == "":
		msg = "failed"
	}
	line := name + ": " + msg
	if first && f.Loc != nil {
		loc := locString(f.Loc)
		if loc != "" && !strings.Contains(line, loc) {
			line += " (" + loc + ")"
		}
	}
	return line
}

// locString is file:line:col, or "" when the loc names no place.
func locString(loc *protocol.Loc) string {
	if loc == nil || loc.File == "" || loc.Line <= 0 {
		return ""
	}
	s := loc.File + ":" + strconv.Itoa(loc.Line)
	if loc.Col > 0 {
		s += ":" + strconv.Itoa(loc.Col)
	}
	return s
}

// sourceWindow is the five lines around the point, each as `path:line: text`,
// read from disk. A file that cannot be read, or a loc that names no line,
// gives "" and the digest says nothing about the source rather than inventing it.
func sourceWindow(loc *protocol.Loc, base string) string {
	if loc == nil || loc.File == "" || loc.Line <= 0 {
		return ""
	}
	path := loc.File
	if !filepath.IsAbs(path) {
		path = filepath.Join(base, path)
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return ""
	}
	lines := splitLines(string(raw))
	if len(lines) == 0 {
		return ""
	}
	from := loc.Line - digestWindow
	if from < 1 {
		from = 1
	}
	to := loc.Line + digestWindow
	if to > len(lines) {
		to = len(lines)
	}
	if from > to {
		return ""
	}
	display := loc.File
	if filepath.IsAbs(display) && base != "" {
		display = relTo(base, filepath.Clean(display))
	}
	var b strings.Builder
	for n := from; n <= to; n++ {
		if n > from {
			b.WriteByte('\n')
		}
		b.WriteString(display)
		b.WriteByte(':')
		b.WriteString(strconv.Itoa(n))
		b.WriteString(": ")
		b.WriteString(lines[n-1])
	}
	return b.String()
}

// locPattern is the `:line:col` tail of a place a message names; the file is
// whatever path sits in front of it, which is how a stack trace, a bundler and
// node's own `file:///…` URL all end.
var locPattern = regexp.MustCompile(`:(\d+):(\d+)`)

// locIn finds the first place a message names that resolves to a file on disk.
// No match, or nothing readable, is nil — the digest then has no window.
func locIn(message, base string) *protocol.Loc {
	for _, m := range locPattern.FindAllStringSubmatchIndex(message, -1) {
		line, lerr := strconv.Atoi(message[m[2]:m[3]])
		col, cerr := strconv.Atoi(message[m[4]:m[5]])
		if lerr != nil || cerr != nil || line <= 0 {
			continue
		}
		file := pathBefore(message[:m[0]])
		if file == "" {
			continue
		}
		path := file
		if st, serr := os.Stat(path); serr != nil || st.IsDir() {
			if filepath.IsAbs(path) {
				continue
			}
			path = filepath.Join(base, path)
			if st, serr := os.Stat(path); serr != nil || st.IsDir() {
				continue
			}
		}
		return &protocol.Loc{File: file, Line: line, Col: col}
	}
	return nil
}

// pathBefore is the file name a message ends with, taken off the text before
// its :line:col: the last run of path characters, with a file:// URL and a
// leading slash before a drive letter turned into a plain path.
func pathBefore(s string) string {
	s = strings.TrimRight(s, " \t\"'([{<")
	start := len(s)
	for start > 0 {
		switch s[start-1] {
		case ' ', '\t', '(', ')', '[', ']', '{', '}', '<', '>', '"', '\'', ',', '=':
			goto done
		}
		start--
	}
done:
	file := s[start:]
	file = strings.TrimPrefix(file, "file://")
	if len(file) > 3 && file[0] == '/' && file[2] == ':' {
		file = file[1:]
	}
	if file == "" || !strings.Contains(file, ".") {
		return ""
	}
	return file
}

// capLines keeps the tail of a long output and says how much it dropped: a
// program that fails says why at the end, not at the start.
func capLines(lines []string, max int) []string {
	if max <= 0 || len(lines) <= max {
		return lines
	}
	dropped := len(lines) - max
	out := make([]string, 0, max+1)
	out = append(out, fmt.Sprintf("(%d earlier lines omitted)", dropped))
	return append(out, lines[dropped:]...)
}

// splitLines splits text into lines, dropping a trailing newline and any CR, so
// the digest reads the same on Windows as on Linux.
func splitLines(s string) []string {
	s = strings.TrimSuffix(s, "\n")
	if s == "" {
		return nil
	}
	lines := strings.Split(s, "\n")
	for i, l := range lines {
		lines[i] = strings.TrimSuffix(l, "\r")
	}
	return lines
}

// oneLine keeps a failure on one line: the digest's rule is one line per
// failure after the first, and a message that arrives with newlines in it would
// break that.
func oneLine(s string) string {
	s = strings.ReplaceAll(s, "\r\n", "\n")
	if !strings.Contains(s, "\n") {
		return strings.TrimSpace(s)
	}
	parts := strings.Split(s, "\n")
	kept := make([]string, 0, len(parts))
	for _, p := range parts {
		if p = strings.TrimSpace(p); p != "" {
			kept = append(kept, p)
		}
	}
	return strings.Join(kept, " | ")
}
