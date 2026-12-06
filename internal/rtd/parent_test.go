package rtd

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

// TestHostDiesWhenItsStdinCloses pins the fix for the orphan found on 7 Dec: a
// gate run is killed by `timeout`, the CLI dies with a job still running, and
// the host it started lived on at 99 % CPU for 48 minutes
// (docs/reports/2026-12-06-job-families.md:62-67). stdin EOF is the signal every
// platform delivers when the process that owns the host goes away, so it has to
// end the running job too, not wait for it to finish.
//
// Red without the fix: the host takes the Shutdown branch, sees a job still
// pending, and never reaches its exit — Done does not close.
func TestHostDiesWhenItsStdinCloses(t *testing.T) {
	path, err := Discover()
	if err != nil {
		t.Skipf("no host binary: %v", err)
	}
	root, err := filepath.Abs("../..")
	if err != nil {
		t.Fatal(err)
	}
	h, err := Start(path)
	if err != nil {
		t.Fatalf("start: %v", err)
	}
	// Wait alone blocks forever while the host is still alive — which is
	// exactly the failure this test is about, so cleanup kills first.
	defer func() {
		h.Kill()
		_ = h.Wait()
	}()

	if err := h.Send(protocol.StartOp{V: protocol.V, Op: "job.start", ID: 1, Job: protocol.Job{
		Entry: "fixtures/isolation/zz-endless.ts",
		Cwd:   root,
		// Empty slices, not nil: the host refuses a null where the protocol says
		// a sequence ("invalid type: null, expected a sequence") and then never
		// starts the job.
		Argv:  []string{},
		Env:   map[string]string{},
		Allow: protocol.Allow{FS: []string{}, Net: []string{}, Env: []string{}},
		// Ten minutes: the test must not pass because the job's own timeout
		// happened to fire first.
		Limits: protocol.Limits{HeapMB: 64, TimeoutMS: 600000},
	}}); err != nil {
		t.Fatalf("send job.start: %v", err)
	}

	started := make(chan struct{})
	go func() {
		for m := range h.Msgs {
			if m.Ev.Ev == "job.start" {
				close(started)
				return
			}
		}
	}()
	select {
	case <-started:
	case <-time.After(20 * time.Second):
		t.Fatal("host never started the job")
	}

	// The CLI dies: its end of the pipe goes away.
	if err := h.stdin.Close(); err != nil {
		t.Fatalf("close stdin: %v", err)
	}

	select {
	case <-h.Done:
	case <-time.After(3 * time.Second):
		t.Fatal("host outlived its stdin: the job kept running after the CLI was gone")
	}
}
