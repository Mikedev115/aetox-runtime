package mcpserver

// run_node: the escape hatch §3's "run with node" button and §6 name. It runs a
// file on the system Node, bounded by a wall clock and a resident-set figure,
// and it neither hangs nor leaves anything behind: the child is put under the
// OS's own handle on a process tree — a Job Object on Windows, its own process
// group elsewhere — so past either limit the whole tree dies and the call
// answers.

import (
	"fmt"
	"os"
	"os/exec"
	"strings"
	"sync/atomic"
	"time"

	"github.com/aetox/aetox-runtime/internal/audit"
	"github.com/aetox/aetox-runtime/internal/protocol"
)

// runNodeArgs is §6's run_node.
type runNodeArgs struct {
	Entry     string   `json:"entry"`
	Args      []string `json:"args"`
	TimeoutMS int      `json:"timeout_ms"`
	MaxRSSMB  int      `json:"max_rss_mb"`
	Cwd       string   `json:"cwd"`
}

// rssPoll is how often a node job's resident set is sampled: fine enough that a
// runaway is caught within a few tens of MB of the cap, coarse enough to cost
// the job nothing measurable.
const rssPoll = 15 * time.Millisecond

// killGrace is how long the call waits for a killed job to be reaped before it
// answers anyway. A tree the OS will not release must not become a hang.
const killGrace = 2 * time.Second

// runNode runs one file on the system node and folds the process into a result.
func (s *Server) runNode(a runNodeArgs) (*ToolResult, error) {
	start := time.Now()
	if a.TimeoutMS <= 0 {
		a.TimeoutMS = 30000
	}
	if a.MaxRSSMB <= 0 {
		a.MaxRSSMB = 256
	}
	root := s.projectRoot()
	cwd := root
	if a.Cwd != "" {
		cwd = resolvePath(root, a.Cwd)
	}
	entry := resolvePath(cwd, a.Entry)
	res := &ToolResult{Lane: laneNode}

	if a.Entry == "" {
		return s.refused(res, start, cwd, &Failure{Code: "invalid-arguments", Message: "entry is required"}), nil
	}
	if st, err := os.Stat(entry); err != nil || st.IsDir() {
		return s.refused(res, start, cwd, &Failure{
			Code:    "not-found",
			Message: "no file at " + entry,
		}), nil
	}
	node, err := exec.LookPath("node")
	if err != nil {
		return s.refused(res, start, cwd, &Failure{
			Code:    "no-node",
			Message: "node is not on PATH; the runtime's own tools do not need it, this one does",
		}), nil
	}

	// The record is written before node starts, because this lane leaves nothing
	// else behind: no host ran the job, so there is no grant decision to write,
	// and this one line is the whole account of what was run (A1 §5.4).
	s.auditNode(a, entry, cwd)

	cmd := exec.Command(node, append([]string{entry}, a.Args...)...)
	cmd.Dir = cwd
	var stdout, stderr strings.Builder
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	cmd.SysProcAttr = procAttr()

	// The tree is made before the process so the child enters it as it starts;
	// releasing it is the last sweep, and it takes anything still running with
	// it (a Job Object closes with every process in it, KILL_ON_JOB_CLOSE).
	tree := newChildTree()
	defer tree.release()
	if err := cmd.Start(); err != nil {
		return s.refused(res, start, cwd, &Failure{Code: "spawn", Message: err.Error()}), nil
	}
	tree.attach(cmd.Process)
	pid := cmd.Process.Pid

	// The sampler answers the memory side: it keeps the peak actually seen and
	// kills the tree the first time the job is past its limit. A process that is
	// gone, or not ours to look at, samples as unreadable and the limit is then
	// what the OS's own tree kill enforces.
	stop := make(chan struct{})
	peakCh := make(chan int64, 1)
	var overRSS int32
	go func() {
		var peak int64
		tick := time.NewTicker(rssPoll)
		defer tick.Stop()
		for {
			select {
			case <-stop:
				peakCh <- peak
				return
			case <-tick.C:
			}
			cur, seen, ok := rssSampleMB(pid)
			if !ok {
				continue
			}
			if seen > peak {
				peak = seen
			}
			if cur > peak {
				peak = cur
			}
			if peak > int64(a.MaxRSSMB) {
				atomic.StoreInt32(&overRSS, 1)
				_ = tree.kill()
				peakCh <- peak
				return
			}
		}
	}()

	wait := make(chan error, 1)
	go func() { wait <- cmd.Wait() }()
	timer := time.NewTimer(time.Duration(a.TimeoutMS) * time.Millisecond)
	timedOut := false
	var werr error
	select {
	case werr = <-wait:
	case <-timer.C:
		timedOut = true
		_ = tree.kill()
		select {
		case werr = <-wait:
		case <-time.After(killGrace):
			// The tree did not come back inside the grace: the call still answers.
		}
	}
	timer.Stop()
	close(stop)
	res.RSSPeak = <-peakCh

	code := 0
	if ee, ok := werr.(*exec.ExitError); ok {
		code = ee.ExitCode()
	}
	rssKilled := atomic.LoadInt32(&overRSS) == 1
	res.OK = werr == nil && !timedOut && !rssKilled
	res.MS = time.Since(start).Milliseconds()

	outLines := splitLines(stdout.String())
	errLines := splitLines(stderr.String())
	output := outLines
	if len(errLines) > 0 {
		output = append(append(output, "--- stderr"), errLines...)
	}

	var summary string
	var fails []digestFailure
	switch {
	case timedOut:
		summary = fmt.Sprintf("0 passed, 1 failed (killed: timeout after %d ms)", a.TimeoutMS)
		res.Failure = &Failure{Code: "killed", Message: "killed: timeout", Reason: "timeout"}
	case rssKilled:
		summary = fmt.Sprintf("0 passed, 1 failed (killed: rss above %d MB)", a.MaxRSSMB)
		res.Failure = &Failure{Code: "killed", Message: "killed: rss", Reason: "rss"}
	case werr != nil:
		summary = fmt.Sprintf("0 passed, 1 failed (node exit %d)", code)
		res.Failure = &Failure{Code: "exit", Message: fmt.Sprintf("node exited with code %d", code)}
	default:
		summary = "1 passed, 0 failed (node exit 0)"
	}
	if res.Failure != nil {
		where := stderr.String() + "\n" + stdout.String()
		fails = []digestFailure{{
			Name:    relTo(root, entry),
			Message: res.Failure.Message,
			Loc:     locIn(where, cwd),
		}}
	}
	res.Digest = buildDigest(digestSpec{Summary: summary, Output: output, Failures: fails, Base: cwd})
	return res, nil
}

// auditNode writes this call's replay record when the session was started with
// --audit. The entry and the directory are recorded resolved, so a replay from
// anywhere runs the same file in the same place, and the limits are recorded
// after the defaults are filled in — what the job ran under, not what the call
// typed. A record that cannot be written is logged and the job runs anyway,
// which is what run_js does.
func (s *Server) auditNode(a runNodeArgs, entry, cwd string) {
	if s.sess == nil || s.sess.Audit == "" {
		return
	}
	s.sess.nextID++
	spec := protocol.Job{
		Entry:  entry,
		Cwd:    cwd,
		Argv:   nonNil(a.Args),
		Limits: protocol.Limits{TimeoutMS: a.TimeoutMS},
	}
	if err := audit.WriteJobLane(s.sess.Audit, s.sess.nextID, spec, audit.LaneNode, a.MaxRSSMB); err != nil {
		s.sess.logf("aetox-rt: audit record %s: %v", s.sess.Audit, err)
	}
}
