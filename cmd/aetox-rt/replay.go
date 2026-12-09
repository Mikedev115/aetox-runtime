package main

import (
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/audit"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/rtd"
)

// cmdReplay re-runs one job from the record an audited run wrote. What it fixes
// and what it cannot is in the usage text, next to `run`'s own flags.
func cmdReplay(args []string) int {
	fs := newFlagSet("replay")
	if err := fs.Parse(args); err != nil {
		failf("replay: %v", err)
		return 2
	}
	rest := fs.Args()
	if len(rest) != 1 {
		failf("replay: want <audit-file>:<job>")
		return 2
	}
	file, job, err := splitAuditRef(rest[0])
	if err != nil {
		failf("replay: %v", err)
		return 2
	}
	rec, err := audit.Find(file, job)
	if err != nil {
		failf("replay: %v", err)
		return 2
	}
	spec := rec.Spec
	if spec.Entry == "" {
		failf("replay: the record for job %d has no entry", job)
		return 2
	}
	if spec.Deterministic == nil && (rec.ClockMS != 0 || rec.Seed != 0) {
		spec.Deterministic = &protocol.Deterministic{ClockMS: rec.ClockMS, Seed: rec.Seed}
	}
	// The replay is not the run it replays: a second copy of the same
	// decisions in the same file would make the evidence lie about its count.
	spec.Audit = ""

	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("replay: %v", err)
		return 2
	}
	h, err := rtd.Start(rtdPath)
	if err != nil {
		failf("replay: %v", err)
		return 2
	}
	defer h.Close(2 * time.Second)

	id := job
	if err := h.Send(protocol.StartOp{V: protocol.V, Op: "job.start", ID: id, Job: spec}); err != nil {
		failf("replay: %v", err)
		return 2
	}
	timeout := time.Duration(spec.Limits.TimeoutMS) * time.Millisecond
	if timeout <= 0 {
		timeout = 30 * time.Second
	}
	wall := time.NewTimer(timeout + 5*time.Second)
	defer wall.Stop()
	cancelled := false

	out := func(raw []byte) {
		writeLine(raw)
	}
	for {
		select {
		case msg, ok := <-h.Msgs:
			if !ok {
				failf("replay: aetox-rtd exited without a terminal event")
				return 2
			}
			ev := msg.Ev
			if ev.ID != 0 && ev.ID != id {
				continue
			}
			switch ev.Ev {
			case "job.result":
				out(msg.Raw)
				if ev.OK != nil && *ev.OK {
					return 0
				}
				return 1
			case "job.error", "job.killed":
				out(msg.Raw)
				return 1
			default:
				out(msg.Raw)
			}
		case <-h.Done:
			failf("replay: aetox-rtd exited without a terminal event")
			return 2
		case <-wall.C:
			if !cancelled {
				cancelled = true
				_ = h.Send(protocol.CancelOp{V: protocol.V, Op: "job.cancel", ID: id})
				wall.Reset(2 * time.Second)
				continue
			}
			failf("replay: job %d did not end after %s", id, timeout)
			return 2
		}
	}
}

// splitAuditRef splits "<file>:<job>" at the last colon, so a Windows drive
// letter and a colon inside a path both survive.
func splitAuditRef(s string) (string, int, error) {
	i := strings.LastIndex(s, ":")
	if i <= 0 || i == len(s)-1 {
		return "", 0, &usageError{"want <audit-file>:<job>"}
	}
	job, err := strconv.Atoi(s[i+1:])
	if err != nil || job <= 0 {
		return "", 0, &usageError{"job must be a positive number: " + s[i+1:]}
	}
	return s[:i], job, nil
}

type usageError struct{ msg string }

func (e *usageError) Error() string { return e.msg }

// writeLine writes one host line and its newline.
func writeLine(raw []byte) {
	os.Stdout.Write(raw)
	os.Stdout.Write([]byte("\n"))
}
