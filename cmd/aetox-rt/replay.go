package main

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"strings"
	"sync"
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
	// A node-lane record names no host job: there is nothing to start, and the
	// system Node is run in the host's place (docs/A1-TOOL-CONTRACT.md §5.4).
	if rec.Lane == audit.LaneNode {
		return replayNode(rec, job)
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

// replayKillGrace is how long a replay waits for a timed-out node to be reaped
// before it answers anyway: a process the OS will not release is not a hang.
const replayKillGrace = 2 * time.Second

// replayNode re-runs one node-lane record on the system Node. It emits the lines
// a replay of an aetox job emits — one out event per line, err for stderr, then
// one terminal job.result or job.killed — so a reader of either lane reads one
// shape. It promises the file, the argv, the directory and the wall limit the
// record holds, and nothing about determinism, which node does not have of its
// own (§5.4). Exit 0 is the job's own exit 0, 1 is anything else, 2 is a replay
// that could not start the job at all.
func replayNode(rec *audit.Record, id int) int {
	if rec.Spec.Entry == "" {
		failf("replay: the record for job %d has no entry", id)
		return 2
	}
	node, err := exec.LookPath("node")
	if err != nil {
		failf("replay: node is not on PATH; a node-lane record is re-run on the system node")
		return 2
	}
	timeout := time.Duration(rec.Spec.Limits.TimeoutMS) * time.Millisecond
	if timeout <= 0 {
		timeout = 30 * time.Second
	}
	cmd := exec.Command(node, append([]string{rec.Spec.Entry}, rec.Spec.Argv...)...)
	if rec.Spec.Cwd != "" {
		cmd.Dir = rec.Spec.Cwd
	}
	// One lock for both streams: the two copies run at once, and a line is whole
	// or it is not written.
	var mu sync.Mutex
	stdout := &lineSink{mu: &mu, ev: "out", id: id}
	stderr := &lineSink{mu: &mu, ev: "err", id: id}
	cmd.Stdout = stdout
	cmd.Stderr = stderr

	start := time.Now()
	if err := cmd.Start(); err != nil {
		failf("replay: %v", err)
		return 2
	}
	wait := make(chan error, 1)
	go func() { wait <- cmd.Wait() }()
	timer := time.NewTimer(timeout)
	var werr error
	got, killed := false, false
	select {
	case werr = <-wait:
		got = true
	case <-timer.C:
		killed = true
		killReplayTree(cmd.Process)
		select {
		case werr = <-wait:
			got = true
		case <-time.After(replayKillGrace):
			// The tree did not come back inside the grace: the replay still answers.
		}
	}
	timer.Stop()
	ms := time.Since(start).Milliseconds()
	if got {
		stdout.flush()
		stderr.flush()
	}
	if killed {
		writeLine(protocol.KilledLine(id, "timeout", ms))
		return 1
	}
	ok := werr == nil
	line, err := json.Marshal(struct {
		V  int    `json:"v"`
		Ev string `json:"ev"`
		ID int    `json:"id"`
		OK bool   `json:"ok"`
		MS int64  `json:"ms"`
	}{protocol.V, "job.result", id, ok, ms})
	if err != nil {
		failf("replay: %v", err)
		return 2
	}
	writeLine(line)
	if ok {
		return 0
	}
	return 1
}

// killReplayTree stops the process the replay started. On Windows node's own
// children go with it, the way the node lane's Job Object takes them; elsewhere
// the direct child is killed and §5.4 says so.
func killReplayTree(p *os.Process) {
	if p == nil {
		return
	}
	if runtime.GOOS == "windows" {
		_ = exec.Command("taskkill", "/T", "/F", "/PID", strconv.Itoa(p.Pid)).Run()
	}
	_ = p.Kill()
}

// lineSink turns a child's bytes into one event line per line of output, the
// shape the host's own stdout lines have: a trailing newline ends a line and is
// not one, and a CR before it is dropped.
func (s *lineSink) Write(p []byte) (int, error) {
	n := len(p)
	s.buf = append(s.buf, p...)
	for {
		i := bytes.IndexByte(s.buf, '\n')
		if i < 0 {
			break
		}
		s.emit(string(bytes.TrimSuffix(s.buf[:i], []byte{'\r'})))
		s.buf = s.buf[i+1:]
	}
	return n, nil
}

// flush emits the last line of output when the child did not end it with one.
// It runs after cmd.Wait, which waits for these writes, so nothing is racing it.
func (s *lineSink) flush() {
	if len(s.buf) == 0 {
		return
	}
	s.emit(string(bytes.TrimSuffix(s.buf, []byte{'\r'})))
	s.buf = nil
}

func (s *lineSink) emit(text string) {
	line, err := json.Marshal(struct {
		V    int    `json:"v"`
		Ev   string `json:"ev"`
		ID   int    `json:"id"`
		Text string `json:"text"`
	}{protocol.V, s.ev, s.id, text})
	if err != nil {
		return
	}
	s.mu.Lock()
	writeLine(line)
	s.mu.Unlock()
}

// lineSink is one stream of a replayed node job, as event lines.
type lineSink struct {
	mu  *sync.Mutex
	ev  string
	id  int
	buf []byte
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
