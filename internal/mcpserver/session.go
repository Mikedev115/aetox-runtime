package mcpserver

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/audit"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/rtd"
)

// wallGrace and cancelGrace are the CLI's guards copied from internal/runner:
// past the host's own timeout the session cancels, then kills the host. The
// host enforces limits.timeout_ms itself; this is what covers a host that
// stops answering.
const (
	wallGrace   = 5 * time.Second
	cancelGrace = 2 * time.Second
	// readyWait is how long the first call waits for the host's `ready` line.
	// A host that never says ready (an older build) is used anyway.
	readyWait = 2 * time.Second
	// prewarmWait is the whole cost of asking an old host for a warm pool: a
	// host that does not know `prewarm` never answers, and the job goes on.
	prewarmWait = 200 * time.Millisecond
	prewarmN    = 2
)

// Session owns the one aetox-rtd host this MCP session talks to. It is spawned
// by the first tool call and kept for the life of the server, so a session pays
// V8's startup once (docs/A1-TOOL-CONTRACT.md §4).
type Session struct {
	RtdPath string
	Cwd     string
	Audit   string
	Allow   protocol.Allow
	// Stateful rides on every job.start this session sends: true keeps the
	// realm between calls, false is the isolate-per-call runtime `run` has.
	// Nil sends no field at all and leaves the host's own default in charge.
	Stateful *bool
	Log      func(format string, a ...any)

	host   *rtd.Host
	nextID int
}

func (s *Session) logf(format string, a ...any) {
	if s.Log != nil {
		s.Log(format, a...)
	}
}

// Close shuts the host down. Safe on a session that never ran a job.
func (s *Session) Close() {
	if s.host == nil {
		return
	}
	s.host.Close(2 * time.Second)
	s.host = nil
}

// ensure starts the host and asks for the warm pool. The pool is an
// optimisation, never a condition: a host that ignores `prewarm` costs the
// 200 ms wait once and runs the job exactly as before.
func (s *Session) ensure() error {
	if s.host != nil {
		return nil
	}
	h, err := rtd.Start(s.RtdPath)
	if err != nil {
		return err
	}
	s.host = h

	ready := time.NewTimer(readyWait)
	defer ready.Stop()
waitReady:
	for {
		select {
		case msg, ok := <-h.Msgs:
			if !ok {
				s.host = nil
				return fmt.Errorf("host exited before it was ready")
			}
			if msg.Ev.Ev == "ready" {
				break waitReady
			}
		case <-ready.C:
			// No ready event: an older host starts jobs from the pipe anyway.
			break waitReady
		}
	}

	if err := h.Send(struct {
		V  int    `json:"v"`
		Op string `json:"op"`
		N  int    `json:"n"`
	}{protocol.V, "prewarm", prewarmN}); err != nil {
		return err
	}
	warm := time.NewTimer(prewarmWait)
	defer warm.Stop()
	for {
		select {
		case msg, ok := <-h.Msgs:
			if !ok {
				s.host = nil
				return fmt.Errorf("host exited during prewarm")
			}
			if msg.Ev.Ev == "prewarmed" {
				return nil
			}
		case <-warm.C:
			s.logf("aetox-rt: host did not answer prewarm in %s; running without a warm pool", prewarmWait)
			return nil
		}
	}
}

// Call is one run_js invocation, already decoded from the tool arguments.
type Call struct {
	Entry     string
	Args      []string
	TimeoutMS int
	MaxHeapMB int
	AllowFS   []string
	AllowNet  []string
	AllowEnv  []string
	Cwd       string
}

// RuntimeError is the one case that is a failed tool call rather than a failed
// program: the runtime could not run the job at all (no host binary, host died
// mid-job, arguments that cannot form a job).
type RuntimeError struct {
	Code    string
	Message string
}

func (e *RuntimeError) Error() string { return e.Code + ": " + e.Message }

// Run executes one job and returns the A1 §1 result. A program that exits
// non-zero is a successful call with ok:false; only *RuntimeError sets
// isError on the MCP response.
func (s *Session) Run(c Call) (*Result, error) {
	if strings.TrimSpace(c.Entry) == "" {
		return nil, &RuntimeError{Code: "invalid-arguments", Message: "entry is required"}
	}
	if c.TimeoutMS <= 0 {
		c.TimeoutMS = 30000
	}
	if c.MaxHeapMB <= 0 {
		c.MaxHeapMB = 64
	}
	cwd := c.Cwd
	if cwd == "" {
		cwd = s.Cwd
	}
	if cwd == "" {
		cwd, _ = os.Getwd()
	}
	if err := s.ensure(); err != nil {
		return nil, &RuntimeError{Code: "host.unavailable", Message: err.Error()}
	}
	h := s.host

	s.nextID++
	id := s.nextID
	job := protocol.Job{
		Entry: entryForHost(c.Entry),
		Cwd:   cwd,
		Argv:  nonNil(c.Args),
		Env:   envFor(union(s.Allow.Env, c.AllowEnv)),
		Allow: protocol.Allow{
			FS:     nonNil(union(s.Allow.FS, c.AllowFS)),
			Net:    nonNil(union(s.Allow.Net, c.AllowNet)),
			Env:    nonNil(union(s.Allow.Env, c.AllowEnv)),
			Run:    []string{},
			Native: []string{},
		},
		Limits: protocol.Limits{HeapMB: c.MaxHeapMB, TimeoutMS: c.TimeoutMS},
		Audit:  s.Audit,
		Raw:    false,
		// Named on every call, never left to the environment: a host shared
		// with a stricter or looser default still runs this session the way
		// the session asked.
		Stateful: s.Stateful,
	}
	// A record next to the host's decisions is what `replay` reads back. It is
	// written before job.start so a host that dies still leaves the job named.
	if s.Audit != "" {
		if err := audit.WriteJob(s.Audit, id, job); err != nil {
			s.logf("aetox-rt: audit record %s: %v", s.Audit, err)
		}
	}

	op := protocol.StartOp{V: protocol.V, Op: "job.start", ID: id, Job: job}
	if err := h.Send(op); err != nil {
		s.dropHost()
		return nil, &RuntimeError{Code: "host.unavailable", Message: "aetox-rtd stopped reading before the job started"}
	}

	wall := time.NewTimer(time.Duration(c.TimeoutMS)*time.Millisecond + wallGrace)
	defer wall.Stop()
	cancelled := false
	var stdout, stderr strings.Builder
	start := time.Now()

	for {
		select {
		case msg, ok := <-h.Msgs:
			if !ok {
				s.dropHost()
				return nil, &RuntimeError{Code: "host.exit", Message: "aetox-rtd exited without a terminal event"}
			}
			ev := msg.Ev
			if ev.ID != 0 && ev.ID != id {
				continue
			}
			switch ev.Ev {
			case "out":
				stdout.WriteString(ev.Text)
				stdout.WriteByte('\n')
			case "err":
				stderr.WriteString(ev.Text)
				stderr.WriteByte('\n')
			case "job.result":
				ok := ev.OK != nil && *ev.OK
				return &Result{
					OK: ok, MS: ev.MS.Or(time.Since(start).Milliseconds()),
					Runtime: runtimeTag(), Stdout: stdout.String(), Stderr: stderr.String(),
				}, nil
			case "job.error":
				if cancelled && ev.Code == "canceled" {
					return killedResult("timeout", nil, time.Since(start), stdout.String(), stderr.String()), nil
				}
				return &Result{
					OK: false, MS: ev.MS.Or(time.Since(start).Milliseconds()),
					Runtime: runtimeTag(), Stdout: stdout.String(), Stderr: stderr.String(),
					Failure: &Failure{Code: ev.Code, Message: ev.Message, Loc: ev.Loc, API: ev.API, Alternative: ev.Alternative},
				}, nil
			case "job.killed":
				return killedResult(ev.Reason, ev.Loc, time.Since(start), stdout.String(), stderr.String()), nil
			}
		case <-h.Done:
			s.dropHost()
			return nil, &RuntimeError{Code: "host.exit", Message: "aetox-rtd exited without a terminal event"}
		case <-wall.C:
			if !cancelled {
				cancelled = true
				_ = h.Send(protocol.CancelOp{V: protocol.V, Op: "job.cancel", ID: id})
				wall.Reset(cancelGrace)
				s.logf("aetox-rt: job %d passed its wall guard, sent job.cancel", id)
				continue
			}
			s.dropHost()
			return killedResult("timeout", nil, time.Since(start), stdout.String(), stderr.String()), nil
		}
	}
}

// dropHost kills a host that stopped answering; the next call starts a fresh
// one, which is the same rule internal/runner applies.
func (s *Session) dropHost() {
	if s.host == nil {
		return
	}
	h := s.host
	h.Kill()
	go func() {
		for range h.Msgs {
		}
	}()
	select {
	case <-h.Done:
	case <-time.After(3 * time.Second):
	}
	_ = h.Wait()
	s.host = nil
}

// killedResult is what a killed job answers with. loc is the source line the
// host saw the job stopped at and is nil when it saw none — a host that stops a
// job between statements has no frame to name, and the failure says so by
// leaving it out rather than by inventing one (docs/A1-TOOL-CONTRACT.md §2).
func killedResult(reason string, loc *protocol.Loc, d time.Duration, stdout, stderr string) *Result {
	if reason == "" {
		reason = "unknown"
	}
	return &Result{
		OK: false, MS: d.Milliseconds(), Runtime: runtimeTag(),
		Stdout: stdout, Stderr: stderr,
		Failure: &Failure{Code: "killed", Message: "killed: " + reason, Reason: reason, Loc: loc},
	}
}

func nonNil(s []string) []string {
	if s == nil {
		return []string{}
	}
	return s
}

// union keeps the first copy of each grant and never returns nil: the host
// reads a missing list as "nothing granted", which is also what an empty one
// means.
func union(a, b []string) []string {
	out := make([]string, 0, len(a)+len(b))
	seen := map[string]bool{}
	for _, list := range [][]string{a, b} {
		for _, v := range list {
			if !seen[v] {
				seen[v] = true
				out = append(out, v)
			}
		}
	}
	return out
}

// envFor copies the values of the granted names; "*" grants every name, the
// same rule internal/runner uses.
func envFor(names []string) map[string]string {
	env := make(map[string]string, len(names))
	for _, name := range names {
		if name == "*" {
			for _, kv := range os.Environ() {
				if k, v, ok := strings.Cut(kv, "="); ok {
					env[k] = v
				}
			}
			continue
		}
		if v, ok := os.LookupEnv(name); ok {
			env[name] = v
		}
	}
	return env
}

// entryForHost gives a bare relative path a "./" so the host resolves it
// against the job's cwd instead of reading it as a package name.
func entryForHost(p string) string {
	if p == "" || filepath.IsAbs(p) || strings.HasPrefix(p, "./") || strings.HasPrefix(p, "../") {
		return p
	}
	return "./" + p
}

// ErrNoResult is returned by a caller that got neither an event nor an error.
var ErrNoResult = errors.New("no result")
