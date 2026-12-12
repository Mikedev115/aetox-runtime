// Package runner drives aetox-rtd: one host process, jobs one at a time, a
// wall guard per job, and an RSS watchdog that kills the host rather than
// letting one job take the machine down with it.
package runner

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/audit"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/rtd"
)

// deterministic clock and seed fixed by RUN-01 §2.
const (
	detClockMS = int64(1700000000000)
	detSeed    = int64(42)
	// wallGrace is how long past the host's own timeout the CLI waits before
	// it cancels, and then before it kills the host.
	wallGrace   = 5 * time.Second
	cancelGrace = 2 * time.Second
)

// Options configure one run.
type Options struct {
	RtdPath       string
	Cwd           string
	Timeout       time.Duration
	HeapMB        int64
	MaxRSSMB      int64
	Deterministic bool
	AllowFS       []string
	AllowNet      []string
	AllowEnv      []string
	AllowRun      []string
	AllowNative   []string
	Workers       int
	// AuditPath names the JSONL file the host writes grant decisions to and
	// this runner writes one replay record to before each job.
	AuditPath string
	Stdout    io.Writer
	Stderr    io.Writer
	// OnEvent receives every host event line (verbatim) that is not the
	// terminal event of the job being waited for.
	OnEvent func(raw []byte)
	// OnResult, when set, is called once for every test file as that file
	// finishes, from the worker goroutine that ran it — so a caller can print
	// one line per file while the rest of the run continues instead of going
	// silent until the last file ends. It may be called from several
	// goroutines at once and must be safe for that. Test still returns every
	// result in file order, whatever order they finished in.
	OnResult func(TestResult)
}

// Terminal is how one job ended. Ev is a protocol event name or "internal"
// when the host died without saying how the job ended.
type Terminal struct {
	Ev       string
	OK       bool
	MS       int64
	Code     string
	Message  string
	Reason   string
	Raw      []byte
	Internal string
	// Loc is the source location the host named in its terminal event, when
	// it named one (job.error does; job.result and job.killed do not).
	Loc *protocol.Loc
}

// Runner owns the host and its budget accounting for one CLI invocation.
type Runner struct {
	opts Options
	host *rtd.Host
	samp *rtd.Sampler

	hosts  int
	kills  int
	nextID int
	peak   int64 // bytes, across every host this run started

	// AETOX_TIMING=1 prints these: the CLI's own view of send → terminal,
	// which is what the host's job time has to be subtracted from before a
	// number can be called the loop's cost.
	jobs    int
	jobWall time.Duration
	started time.Time
}

// New builds a runner.
func New(opts Options) *Runner {
	if opts.Timeout <= 0 {
		opts.Timeout = 30 * time.Second
	}
	if opts.HeapMB <= 0 {
		opts.HeapMB = 64
	}
	if opts.Workers <= 0 {
		opts.Workers = 1
	}
	if opts.Cwd == "" {
		opts.Cwd, _ = os.Getwd()
	}
	if opts.Stdout == nil {
		opts.Stdout = os.Stdout
	}
	if opts.Stderr == nil {
		opts.Stderr = os.Stderr
	}
	return &Runner{opts: opts, started: time.Now()}
}

// Hosts is how many aetox-rtd processes this run started.
func (r *Runner) Hosts() int { return r.hosts }

// Kills is how many times the CLI had to SIGKILL the host.
func (r *Runner) Kills() int { return r.kills }

// PeakRSSMB is the highest resident set any host reached, in MB.
func (r *Runner) PeakRSSMB() int64 { return r.peak / (1024 * 1024) }

// SelfPeakRSSMB is this CLI process's own high-water mark, in MB. It is
// reported next to the host peak so "runner ≤ 400 MB" can be checked either
// way: the CLI that a shell times, and the host it drove.
func (r *Runner) SelfPeakRSSMB() int64 { return selfPeakRSSMB() }

func selfPeakRSSMB() int64 {
	b, err := os.ReadFile("/proc/self/status")
	if err != nil {
		return 0
	}
	for _, line := range strings.Split(string(b), "\n") {
		if !strings.HasPrefix(line, "VmHWM:") {
			continue
		}
		f := strings.Fields(line)
		if len(f) < 2 {
			break
		}
		kb, err := strconv.ParseInt(f[1], 10, 64)
		if err != nil {
			break
		}
		return kb / 1024
	}
	return 0
}

func (r *Runner) ensureHost() error {
	if r.host != nil {
		return nil
	}
	h, err := rtd.Start(r.opts.RtdPath)
	if err != nil {
		return err
	}
	s := rtd.NewSampler(h.PID, r.opts.MaxRSSMB*1024*1024)
	s.Start()
	r.host, r.samp = h, s
	r.hosts++
	// No wait for a ready event: a job.start written now sits in the pipe
	// until the host reads it, so waiting only adds startup time to every
	// run. If the host never starts, its job timeout and the wall guard say
	// so. A host that does emit ready has that line passed through like any
	// other event.
	return nil
}

func (r *Runner) emit(raw []byte) {
	if r.opts.OnEvent != nil {
		r.opts.OnEvent(raw)
	}
}

// Close shuts the host down and folds its peak RSS into the run total.
func (r *Runner) Close() {
	if r.host == nil {
		return
	}
	r.foldPeak()
	r.samp.Stop()
	r.host.Close(3 * time.Second)
	r.host, r.samp = nil, nil
	if os.Getenv("AETOX_TIMING") != "" {
		fmt.Fprintf(r.opts.Stderr,
			"timing cli-summary jobs=%d job-wall=%.2f ms run-wall=%.2f ms\n",
			r.jobs, float64(r.jobWall)/1e6, float64(time.Since(r.started))/1e6)
	}
}

func (r *Runner) foldPeak() {
	if r.samp == nil {
		return
	}
	if p := r.samp.Peak(); p > r.peak {
		r.peak = p
	}
}

// killHost SIGKILLs the host and forgets it; the next job starts a fresh one.
func (r *Runner) killHost() {
	h := r.host
	if h == nil {
		return
	}
	r.foldPeak()
	r.samp.Stop()
	h.Kill()
	// Keep draining so the reader goroutine can reach EOF and close Msgs.
	go func() {
		for range h.Msgs {
		}
	}()
	select {
	case <-h.Done:
	case <-time.After(3 * time.Second):
	}
	_ = h.Wait()
	r.host, r.samp = nil, nil
	r.kills++
}

// spec is the job.start body for one entry.
func (r *Runner) spec(id int, entry string, argv []string) protocol.Job {
	env := make(map[string]string, len(r.opts.AllowEnv))
	for _, name := range r.opts.AllowEnv {
		// "*" grants the whole environment by value: the host allows any name
		// only if it holds a value for it, so copying the names alone would
		// still deny every read.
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
	job := protocol.Job{
		Entry: entryForHost(entry),
		Cwd:   r.opts.Cwd,
		Argv:  argv,
		Env:   env,
		Allow: protocol.Allow{
			FS:     nonNil(r.opts.AllowFS),
			Net:    nonNil(r.opts.AllowNet),
			Env:    nonNil(r.opts.AllowEnv),
			Run:    nonNil(r.opts.AllowRun),
			Native: nonNil(r.opts.AllowNative),
		},
		Limits: protocol.Limits{
			HeapMB:    int(r.opts.HeapMB),
			TimeoutMS: int(r.opts.Timeout / time.Millisecond),
		},
		Audit: r.opts.AuditPath,
	}
	if job.Argv == nil {
		job.Argv = []string{}
	}
	if r.opts.Deterministic {
		job.Deterministic = &protocol.Deterministic{ClockMS: detClockMS, Seed: detSeed}
	}
	return job
}

// entryForHost keeps a path as typed when it is already absolute or explicitly
// relative, and gives a bare relative path a "./" so the host resolves it
// against the job's cwd instead of reading it as a package name. The path the
// user typed is what the report shows either way.
//
// filepath.IsAbs is what makes "D:\work\a.ts" stay absolute on Windows; the
// prefix tests alone would turn it into "./D:\work\a.ts" and the host would
// look for that inside the job's cwd.
func entryForHost(p string) string {
	if p == "" || filepath.IsAbs(p) || strings.HasPrefix(p, "./") || strings.HasPrefix(p, "../") {
		return p
	}
	return "./" + p
}

func nonNil(s []string) []string {
	if s == nil {
		return []string{}
	}
	return s
}

// Job runs one entry and waits for how it ended. Everything the host says
// before the terminal event is passed to OnEvent verbatim.
func (r *Runner) Job(entry string, argv []string) Terminal {
	if err := r.ensureHost(); err != nil {
		return Terminal{Ev: "internal", Internal: err.Error()}
	}
	r.nextID++
	id := r.nextID
	h, samp := r.host, r.samp

	op := protocol.StartOp{V: protocol.V, Op: "job.start", ID: id, Job: r.spec(id, entry, argv)}
	if r.opts.AuditPath != "" {
		if err := audit.WriteJob(r.opts.AuditPath, id, op.Job); err != nil {
			fmt.Fprintf(r.opts.Stderr, "aetox-rt: audit record %s: %v\n", r.opts.AuditPath, err)
		}
	}
	sent := time.Now()
	if err := h.Send(op); err != nil {
		return r.hostGone(id, time.Now(), err)
	}
	samp.Arm()
	defer samp.Disarm()
	defer func() {
		r.jobs++
		r.jobWall += time.Since(sent)
	}()
	start := time.Now()

	wall := time.NewTimer(r.opts.Timeout + wallGrace)
	defer wall.Stop()
	cancelled := false
	for {
		select {
		case msg, ok := <-h.Msgs:
			if !ok {
				return r.hostGone(id, start, nil)
			}
			ev := msg.Ev
			if ev.ID != 0 && ev.ID != id {
				continue
			}
			switch ev.Ev {
			case "job.result":
				return Terminal{
					Ev: "job.result", OK: ev.OK != nil && *ev.OK,
					MS: ev.MS.Or(time.Since(start).Milliseconds()), Raw: msg.Raw,
				}
			case "job.error":
				// A host that ends a cancelled job with job.error/canceled is
				// saying "you stopped it": the reason was the wall guard, so
				// the job is a timeout, not an ordinary failure.
				if cancelled && ev.Code == "canceled" {
					return Terminal{Ev: "job.killed", Reason: "timeout", MS: time.Since(start).Milliseconds()}
				}
				return Terminal{
					Ev: "job.error", Code: ev.Code, Message: ev.Message,
					MS: ev.MS.Or(time.Since(start).Milliseconds()), Raw: msg.Raw,
					Loc: ev.Loc,
				}
			case "job.killed":
				return Terminal{
					Ev: "job.killed", Reason: ev.Reason,
					MS: ev.MS.Or(time.Since(start).Milliseconds()), Raw: msg.Raw,
				}
			default:
				r.emit(msg.Raw)
			}
		case <-h.Done:
			return r.hostGone(id, start, nil)
		case <-samp.Trip():
			ms := time.Since(start).Milliseconds()
			r.killHost()
			return Terminal{Ev: "job.killed", Reason: "rss", MS: ms}
		case <-wall.C:
			if !cancelled {
				cancelled = true
				_ = h.Send(protocol.CancelOp{V: protocol.V, Op: "job.cancel", ID: id})
				wall.Reset(cancelGrace)
				fmt.Fprintf(r.opts.Stderr,
					"aetox-rt: job %d passed its wall guard (%s), sent job.cancel\n",
					id, r.opts.Timeout+wallGrace)
				continue
			}
			ms := time.Since(start).Milliseconds()
			r.killHost()
			return Terminal{Ev: "job.killed", Reason: "timeout", MS: ms}
		}
	}
}

// hostGone handles a host that stopped talking. A job that finished its line
// just before the process left still counts as finished.
func (r *Runner) hostGone(id int, start time.Time, sendErr error) Terminal {
	tripped := r.samp != nil && r.samp.Tripped()
	readErr := r.host.ReadErr
	term, ok := r.drain(id, start)
	if tripped && !ok {
		r.killHost()
		return Terminal{Ev: "job.killed", Reason: "rss", MS: time.Since(start).Milliseconds()}
	}
	if ok {
		r.killHost()
		return term
	}
	// The host stopped talking. Give it a moment to report its own exit
	// status, so the message says why rather than just that it is gone.
	exited := make(chan struct{})
	go func() {
		_ = r.host.Wait()
		close(exited)
	}()
	var exitStr string
	select {
	case <-exited:
		exitStr = r.host.ExitString()
	case <-time.After(time.Second):
	}
	r.killHost()

	msg := "aetox-rtd exited without a terminal event"
	if exitStr != "" {
		msg = "aetox-rtd exited without a terminal event (" + exitStr + "); its stderr has the reason"
	}
	if readErr != nil {
		msg = readErr.Error()
	}
	if sendErr != nil {
		// The host stopped reading before the job arrived. Say that in words,
		// with its exit status, rather than echoing a broken-pipe error.
		msg = "aetox-rtd stopped reading before the job started"
		if exitStr != "" {
			msg = "aetox-rtd stopped reading before the job started (" + exitStr + ")"
		}
	}
	return Terminal{Ev: "internal", Internal: msg, MS: time.Since(start).Milliseconds()}
}

// drain reads whatever the host already wrote for id before it closed.
func (r *Runner) drain(id int, start time.Time) (Terminal, bool) {
	for msg := range r.host.Msgs {
		ev := msg.Ev
		if ev.ID != 0 && ev.ID != id {
			continue
		}
		switch ev.Ev {
		case "job.result":
			return Terminal{Ev: "job.result", OK: ev.OK != nil && *ev.OK, MS: ev.MS.Or(time.Since(start).Milliseconds()), Raw: msg.Raw}, true
		case "job.error":
			return Terminal{Ev: "job.error", Code: ev.Code, Message: ev.Message, MS: ev.MS.Or(time.Since(start).Milliseconds()), Raw: msg.Raw, Loc: ev.Loc}, true
		case "job.killed":
			return Terminal{Ev: "job.killed", Reason: ev.Reason, MS: ev.MS.Or(time.Since(start).Milliseconds()), Raw: msg.Raw}, true
		}
	}
	return Terminal{}, false
}
