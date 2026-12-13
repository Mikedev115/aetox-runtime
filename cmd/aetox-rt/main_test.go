package main

import (
	"encoding/json"
	"testing"

	"github.com/aetox/aetox-runtime/internal/runner"
)

// The per-file line is the schema a caller parses, so the skipped count has to
// arrive as a number on it — and stay off it when it is zero, which is the line
// every run that skips nothing has always printed.
func TestTestLineReportsSkipped(t *testing.T) {
	line := newTestLine(runner.TestResult{File: "a.test.ts", OK: true, MS: 12, Skipped: 3})
	b, err := json.Marshal(line)
	if err != nil {
		t.Fatal(err)
	}
	var got map[string]any
	if err := json.Unmarshal(b, &got); err != nil {
		t.Fatal(err)
	}
	if got["skipped"] != float64(3) {
		t.Errorf("skipped is %v in %s, want 3", got["skipped"], b)
	}
	if got["ok"] != true || got["file"] != "a.test.ts" {
		t.Errorf("the line lost what it already said: %s", b)
	}

	none := newTestLine(runner.TestResult{File: "b.test.ts", OK: true})
	b, err = json.Marshal(none)
	if err != nil {
		t.Fatal(err)
	}
	var plain map[string]any
	if err := json.Unmarshal(b, &plain); err != nil {
		t.Fatal(err)
	}
	if _, present := plain["skipped"]; present {
		t.Errorf("a file that skipped nothing carries the field anyway: %s", b)
	}
}
