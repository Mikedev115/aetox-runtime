package report

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

// reset clears the package state, so one test's numbers are not the next's.
// Tests in this package share the package-level accumulator an install shares
// between its workers.
func reset() {
	mu.Lock()
	cur = Report{}
	fetchFirst, fetchLast = time.Time{}, time.Time{}
	extractFirst, extractLast = time.Time{}, time.Time{}
	mu.Unlock()
}

// enable turns the report on and hands the test a clean accumulator.
func enable(t *testing.T) {
	t.Helper()
	t.Setenv("AETOX_INSTALL_REPORT", "1")
	reset()
	t.Cleanup(reset)
}

// A single call is its own span: with one worker the wall and the sum are the
// same number, which is what makes the new key safe to add to a one-worker run.
func TestExtractWallSingleCallIsItsOwnDuration(t *testing.T) {
	enable(t)
	AddExtract(150 * time.Millisecond)
	r := Snapshot()
	if r.ExtractMS != 150 {
		t.Fatalf("extract_ms = %d, want 150", r.ExtractMS)
	}
	if r.ExtractWallMS != 150 {
		t.Fatalf("extract_wall_ms = %d, want 150: one call's span is its own duration", r.ExtractWallMS)
	}
}

// Two workers, 200 ms each, the second starting ~50 ms into the first: the sum
// is 400 ms and the span is ~250 ms. Only the span is a wall time, and the sum
// must still be the sum — that is the whole distinction.
func TestExtractWallOverlapIsSpanNotSum(t *testing.T) {
	enable(t)
	AddExtract(200 * time.Millisecond)
	time.Sleep(50 * time.Millisecond)
	AddExtract(200 * time.Millisecond)
	r := Snapshot()
	if r.ExtractMS != 400 {
		t.Fatalf("extract_ms = %d, want 400 (sum over workers, unchanged)", r.ExtractMS)
	}
	// ~250 ms of span, allowing for a sleepy timer. The upper bound is what
	// matters: 400 would mean the wall had been taken from the sum.
	if r.ExtractWallMS < 245 || r.ExtractWallMS >= 400 {
		t.Fatalf("extract_wall_ms = %d, want the ~250 ms span, not the 400 ms sum", r.ExtractWallMS)
	}
	if r.ExtractWallMS > r.ExtractMS {
		t.Fatalf("extract_wall_ms = %d exceeds extract_ms = %d; a span cannot outrun the sum", r.ExtractWallMS, r.ExtractMS)
	}
}

// The same two-call shape for the download phase, since it is a separate
// accumulator with its own bookkeeping.
func TestFetchWallOverlapIsSpanNotSum(t *testing.T) {
	enable(t)
	AddFetch(200*time.Millisecond, 1024)
	time.Sleep(50 * time.Millisecond)
	AddFetch(200*time.Millisecond, 2048)
	r := Snapshot()
	if r.FetchMS != 400 {
		t.Fatalf("fetch_ms = %d, want 400 (sum over workers, unchanged)", r.FetchMS)
	}
	if r.FetchWallMS < 245 || r.FetchWallMS >= 400 {
		t.Fatalf("fetch_wall_ms = %d, want the ~250 ms span, not the 400 ms sum", r.FetchWallMS)
	}
	if r.Tarballs != 2 || r.TarballBytes != 3072 {
		t.Fatalf("tarballs = %d, tarball_bytes = %d, want 2 and 3072", r.Tarballs, r.TarballBytes)
	}
}

// Nothing recorded means no span, not a span from the zero time.
func TestWallKeysAreZeroWithoutCalls(t *testing.T) {
	enable(t)
	r := Snapshot()
	if r.ExtractWallMS != 0 || r.FetchWallMS != 0 {
		t.Fatalf("extract_wall_ms = %d, fetch_wall_ms = %d, want 0 and 0 before any work", r.ExtractWallMS, r.FetchWallMS)
	}
}

// The two keys have to reach the one printed line, and the old ones have to
// still be on it.
func TestReportLineCarriesBothWalls(t *testing.T) {
	enable(t)
	AddFetch(20*time.Millisecond, 10)
	AddExtract(20 * time.Millisecond)
	SetLink(5*time.Millisecond, 3, 2)

	var buf bytes.Buffer
	WriteIfEnabled(&buf)
	line := strings.TrimSpace(buf.String())
	body, ok := strings.CutPrefix(line, "install.report ")
	if !ok {
		t.Fatalf("line is not an install.report line: %q", line)
	}
	var got map[string]any
	if err := json.Unmarshal([]byte(body), &got); err != nil {
		t.Fatalf("report is not JSON: %v (%q)", err, body)
	}
	for _, k := range []string{
		"resolve_ms", "packuments", "packument_bytes",
		"fetch_ms", "fetch_wall_ms", "tarballs", "tarball_bytes",
		"extract_ms", "extract_wall_ms",
		"link_ms", "files", "hardlinks",
	} {
		if _, ok := got[k]; !ok {
			t.Errorf("report line is missing %q: %s", k, body)
		}
	}
}
