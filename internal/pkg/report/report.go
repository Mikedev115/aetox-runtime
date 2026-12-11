// Package report carries the numbers one install cost, from the parts that
// spend them to the one line that prints them.
//
// An install has four phases that can each be slow for a different reason — the
// registry round trips that pick versions, the tarball downloads, the inflate
// and extract, and the hardlink pass that builds node_modules — and they happen
// in two different packages. Without one place that adds them up, "the install
// takes 98 seconds" says nothing about which of the four to work on, so this is
// that place: every phase adds its own share, and the end of the install prints
// the total as one line, with the install's decision about lifecycle scripts
// beside it.
//
// Two of the phases run on a pool of goroutines, so each is counted twice and
// the two numbers answer different questions. FetchMS and ExtractMS add up every
// worker's own duration: they say how much work there was, and with eight
// workers they can be eight times the clock. FetchWallMS and ExtractWallMS are
// the clock — from the first worker's start to the last worker's end — and are
// the only ones a rate can be taken from. Reading the sum as a wall is a mistake
// this package made once; the pair is here so it cannot be made again.
//
// It is off unless AETOX_INSTALL_REPORT is set in the environment, so an
// ordinary install costs one getenv and prints nothing new.
package report

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"sync"
	"time"
)

// Report is what one install spent, in the phases the brief splits it into.
// Every duration is milliseconds and every byte count is of what came over the
// wire, so a report can be read beside a network capture.
type Report struct {
	ResolveMS      int64 `json:"resolve_ms"`
	Packuments     int   `json:"packuments"`
	PackumentBytes int64 `json:"packument_bytes"`
	FetchMS        int64 `json:"fetch_ms"`
	FetchWallMS    int64 `json:"fetch_wall_ms"`
	Tarballs       int   `json:"tarballs"`
	TarballBytes   int64 `json:"tarball_bytes"`
	ExtractMS      int64 `json:"extract_ms"`
	ExtractWallMS  int64 `json:"extract_wall_ms"`
	LinkMS         int64 `json:"link_ms"`
	Files          int   `json:"files"`
	Hardlinks      int   `json:"hardlinks"`
	// Protocol is the HTTP version the registry answered on ("HTTP/2.0"), so a
	// claim that the client negotiated h2 is checkable from the same line.
	Protocol string `json:"protocol,omitempty"`
	// ScriptsRan and ScriptsSkipped are the packages whose lifecycle scripts
	// ran because the caller named them, and those left unrun because it did
	// not, as "name@version". They are on this line so a benchmark log shows
	// what an install did not execute as plainly as what it spent.
	ScriptsRan     []string `json:"scripts_ran"`
	ScriptsSkipped []string `json:"scripts_skipped"`
}

var (
	mu  sync.Mutex
	cur Report

	// The span each pooled phase covered: the earliest start any worker reported
	// and the latest end. A worker's start is derived at its call site as now-d,
	// so it only has to say how long its own slice took.
	fetchFirst, fetchLast     time.Time
	extractFirst, extractLast time.Time
)

// Enabled reports whether this run should carry and print numbers.
func Enabled() bool { return os.Getenv("AETOX_INSTALL_REPORT") != "" }

// AddResolve records how long resolution took.
func AddResolve(d time.Duration) {
	if d <= 0 || !Enabled() {
		return
	}
	mu.Lock()
	cur.ResolveMS += d.Milliseconds()
	mu.Unlock()
}

// AddPackument records one registry install document and its size.
func AddPackument(n int) {
	if !Enabled() {
		return
	}
	mu.Lock()
	cur.Packuments++
	cur.PackumentBytes += int64(n)
	mu.Unlock()
}

// AddFetch records the download part of one tarball: the bytes off the wire,
// not the inflate that follows.
//
// FetchMS is the sum over workers, FetchWallMS the span they covered together.
// d goes into the sum; the span falls out of when this call must have begun and
// ended, so a worker held up behind seven others widens the span and not the sum.
func AddFetch(d time.Duration, n int) {
	if !Enabled() {
		return
	}
	end := time.Now()
	start := end.Add(-d)
	mu.Lock()
	cur.FetchMS += d.Milliseconds()
	cur.Tarballs++
	cur.TarballBytes += int64(n)
	if fetchFirst.IsZero() || start.Before(fetchFirst) {
		fetchFirst = start
	}
	if end.After(fetchLast) {
		fetchLast = end
	}
	mu.Unlock()
}

// AddExtract records how long one tarball took to inflate and write out.
//
// ExtractMS is the sum over workers, ExtractWallMS the span they covered
// together. The two agree for one worker and diverge as the pool widens, which
// is the point: only the wall can be divided by a file count and set beside
// another tool's.
func AddExtract(d time.Duration) {
	if !Enabled() {
		return
	}
	end := time.Now()
	start := end.Add(-d)
	mu.Lock()
	cur.ExtractMS += d.Milliseconds()
	if extractFirst.IsZero() || start.Before(extractFirst) {
		extractFirst = start
	}
	if end.After(extractLast) {
		extractLast = end
	}
	mu.Unlock()
}

// SetLink records the hardlink pass: its wall time and what it placed.
func SetLink(d time.Duration, files, hardlinks int) {
	if !Enabled() {
		return
	}
	mu.Lock()
	cur.LinkMS = d.Milliseconds()
	cur.Files = files
	cur.Hardlinks = hardlinks
	mu.Unlock()
}

// SetProtocol records the HTTP version the registry answered on.
func SetProtocol(proto string) {
	if proto == "" || !Enabled() {
		return
	}
	mu.Lock()
	if cur.Protocol == "" { // the first answer speaks for the connection reuse that follows
		cur.Protocol = proto
	}
	mu.Unlock()
}

// SetScripts records the install's decision about lifecycle scripts: which
// packages ran theirs because they were named, and which were left unrun.
func SetScripts(ran, skipped []string) {
	if !Enabled() {
		return
	}
	mu.Lock()
	cur.ScriptsRan = ran
	cur.ScriptsSkipped = skipped
	mu.Unlock()
}

// Snapshot returns the numbers so far. The two wall spans are worked out here,
// from the first start and last end seen, so they are right whatever order the
// workers finished in.
func Snapshot() Report {
	mu.Lock()
	defer mu.Unlock()
	r := cur
	// The two script keys are always lists on the line, empty when nothing was
	// decided, so a reader never has to tell null from "none".
	if r.ScriptsRan == nil {
		r.ScriptsRan = []string{}
	}
	if r.ScriptsSkipped == nil {
		r.ScriptsSkipped = []string{}
	}
	if !fetchFirst.IsZero() {
		r.FetchWallMS = fetchLast.Sub(fetchFirst).Milliseconds()
	}
	if !extractFirst.IsZero() {
		r.ExtractWallMS = extractLast.Sub(extractFirst).Milliseconds()
	}
	return r
}

// Write prints the report as the one line an install ends with:
//
//	install.report {"resolve_ms":812,...}
//
// The prefix is there to be grepped for; what follows it is one JSON object.
func Write(w io.Writer) error {
	r := Snapshot()
	b, err := json.Marshal(r)
	if err != nil {
		return err
	}
	_, err = fmt.Fprintf(w, "install.report %s\n", b)
	return err
}

// WriteIfEnabled prints the line when this run asked for it, and does nothing
// otherwise.
func WriteIfEnabled(w io.Writer) {
	if Enabled() {
		_ = Write(w)
	}
}
