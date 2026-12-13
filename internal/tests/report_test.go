package tests

import (
	"encoding/json"
	"testing"
)

// The shim reports a file's skipped tests beside the pass and the failures, and
// a file whose tests were all skipped is a file that ran: the count is additive
// and nothing in the verdict reads it.
func TestReportCarriesSkipped(t *testing.T) {
	// The shape the shim answers with: the counts at the top, the per-test
	// list under flat, and a skipped test named there too.
	const line = `{"passed":2,"failed":0,"skipped":3,` +
		`"failures":[],"flat":[{"name":"a","skipped":false},{"name":"b","skipped":true}]}`
	var rep Report
	if err := json.Unmarshal([]byte(line), &rep); err != nil {
		t.Fatal(err)
	}
	if rep.Skipped != 3 {
		t.Errorf("skipped is %d, want 3", rep.Skipped)
	}
	if rep.Passed != 2 || rep.Failed != 0 {
		t.Errorf("passed/failed are %d/%d, want 2/0: skipped must not be counted as either", rep.Passed, rep.Failed)
	}
	if !rep.OK() {
		t.Error("a file that skipped tests and failed none is not OK")
	}

	// An all-skipped file still ran, so it is not the empty report a file that
	// never loaded leaves behind.
	var allSkipped Report
	if err := json.Unmarshal([]byte(`{"passed":0,"failed":0,"skipped":4,"failures":[]}`), &allSkipped); err != nil {
		t.Fatal(err)
	}
	if allSkipped.Skipped != 4 || !allSkipped.OK() {
		t.Errorf("all-skipped file: skipped=%d ok=%v, want 4 and true", allSkipped.Skipped, allSkipped.OK())
	}

	// A report from a shim without the field, and a pass, keep their shape: the
	// field is omitted at zero, so a run that skips nothing reads as before.
	var plain Report
	if err := json.Unmarshal([]byte(`{"passed":1,"failed":0,"failures":[]}`), &plain); err != nil {
		t.Fatal(err)
	}
	if plain.Skipped != 0 {
		t.Errorf("skipped is %d for a report without the field, want 0", plain.Skipped)
	}
	out, err := json.Marshal(plain)
	if err != nil {
		t.Fatal(err)
	}
	if string(out) != `{"passed":1,"failed":0,"failures":[],"loadError":""}` {
		t.Errorf("a report with no skips marshals as %s: the field must stay out of it", out)
	}
}
