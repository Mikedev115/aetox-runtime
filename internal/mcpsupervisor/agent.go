package mcpsupervisor

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"sort"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/rtd"
)

const handshakeTimeout = 5 * time.Second

type rpcMsg struct {
	JSONRPC string           `json:"jsonrpc"`
	ID      *json.RawMessage `json:"id,omitempty"`
	Method  string           `json:"method,omitempty"`
	Params  json.RawMessage  `json:"params,omitempty"`
	Result  json.RawMessage  `json:"result,omitempty"`
	Error   *rpcError        `json:"error,omitempty"`
}

type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

// agentError is a tool call that could not reach a program: the server is
// gone, capped or restarting. The agent's screen sees it as an MCP tool result
// with isError:true and the code below, never as a JSON-RPC protocol error.
type agentError struct {
	Code    string
	Message string
}

func (e *agentError) Error() string { return e.Code + ": " + e.Message }

// agent is one supervised MCP server process.
type agent struct {
	name string
	cfg  Server
	sup  *Supervisor

	mu       sync.Mutex
	cmd      *exec.Cmd
	stdin    io.WriteCloser
	samp     *rtd.Sampler
	tools    []map[string]any
	state    string // starting | ready | failed
	code     string // why it failed, when state is failed
	restarts int
	nextID   int64
	waiters  map[int64]chan *rpcMsg
	gen      int
	done     chan struct{}
	exitCode int
	killWhy  string // "", "rss", "timeout"
	peak     int64

	wmu sync.Mutex
}

func newAgent(sup *Supervisor, name string, cfg Server) *agent {
	return &agent{name: name, cfg: cfg, sup: sup, state: "starting", waiters: map[int64]chan *rpcMsg{}}
}

// start spawns the child, samples it and completes the MCP handshake. A
// handshake that fails is a server that cannot be used: it is killed and
// marked failed rather than left running with no tools.
func (a *agent) start() error {
	cmd := exec.Command(a.cfg.Command, a.cfg.Args...)
	cmd.Dir = a.cfg.Cwd
	env := os.Environ()
	keys := make([]string, 0, len(a.cfg.Env))
	for k := range a.cfg.Env {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		env = append(env, k+"="+a.cfg.Env[k])
	}
	cmd.Env = env
	setProcAttr(cmd)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	cmd.Stderr = &prefixWriter{w: a.sup.logw, prefix: "[" + a.name + "] "}
	if err := cmd.Start(); err != nil {
		return err
	}

	a.mu.Lock()
	a.gen++
	gen := a.gen
	a.cmd = cmd
	a.stdin = stdin
	a.state = "starting"
	a.code = ""
	a.killWhy = ""
	a.exitCode = 0
	a.tools = nil
	a.done = make(chan struct{})
	done := a.done
	a.mu.Unlock()

	if a.cfg.Limits.RSSMB > 0 {
		s := rtd.NewSampler(cmd.Process.Pid, int64(a.cfg.Limits.RSSMB)<<20)
		s.Start()
		s.Arm()
		a.mu.Lock()
		a.samp = s
		a.mu.Unlock()
		go a.watchRSS(gen, s, done)
	}
	go a.readLoop(gen, stdout)
	go a.waitLoop(gen, cmd)

	if err := a.handshake(gen); err != nil {
		a.sup.logf("supervisor: %s: handshake: %v", a.name, err)
		a.markFailed("mcp.server.start")
		return err
	}
	a.mu.Lock()
	if a.gen == gen {
		a.state = "ready"
	}
	a.mu.Unlock()
	a.sup.logf("supervisor: %s: ready, %d tool(s)", a.name, a.toolCount())
	return nil
}

func (a *agent) toolCount() int {
	a.mu.Lock()
	defer a.mu.Unlock()
	return len(a.tools)
}

// handshake is initialize → notifications/initialized → tools/list, the three
// messages a server needs before it can be proxied.
func (a *agent) handshake(gen int) error {
	params := map[string]any{
		"protocolVersion": "2024-11-05",
		"capabilities":    map[string]any{},
		"clientInfo":      map[string]any{"name": "aetox-rt-supervisor", "version": "0.1.0"},
	}
	res, err := a.request(gen, "initialize", params, handshakeTimeout)
	if err != nil {
		return err
	}
	if res.Error != nil {
		return fmt.Errorf("initialize: %s", res.Error.Message)
	}
	if err := a.send(map[string]any{"jsonrpc": "2.0", "method": "notifications/initialized"}); err != nil {
		return err
	}
	res, err = a.request(gen, "tools/list", map[string]any{}, handshakeTimeout)
	if err != nil {
		return err
	}
	var out struct {
		Tools []map[string]any `json:"tools"`
	}
	if err := json.Unmarshal(res.Result, &out); err != nil {
		return fmt.Errorf("tools/list: %v", err)
	}
	a.mu.Lock()
	a.tools = out.Tools
	a.mu.Unlock()
	return nil
}

func (a *agent) send(v any) error {
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	a.wmu.Lock()
	defer a.wmu.Unlock()
	stdin := a.stdin
	if stdin == nil {
		return errors.New("server is not running")
	}
	_, err = stdin.Write(append(b, '\n'))
	return err
}

// request sends one JSON-RPC request and waits for its response, the process
// ending, or the timeout.
func (a *agent) request(gen int, method string, params any, timeout time.Duration) (*rpcMsg, error) {
	a.mu.Lock()
	if a.gen != gen || a.done == nil {
		a.mu.Unlock()
		return nil, errors.New("server is not running")
	}
	a.nextID++
	id := a.nextID
	ch := make(chan *rpcMsg, 1)
	a.waiters[id] = ch
	done := a.done
	a.mu.Unlock()
	defer func() {
		a.mu.Lock()
		delete(a.waiters, id)
		a.mu.Unlock()
	}()

	if err := a.send(map[string]any{"jsonrpc": "2.0", "id": id, "method": method, "params": params}); err != nil {
		return nil, err
	}
	select {
	case m := <-ch:
		return m, nil
	case <-done:
		return nil, a.diedError()
	case <-time.After(timeout):
		return nil, &agentError{Code: "mcp.server.timeout", Message: fmt.Sprintf("%s did not answer %s in %s", a.name, method, timeout)}
	}
}

func (a *agent) diedError() *agentError {
	a.mu.Lock()
	defer a.mu.Unlock()
	switch a.killWhy {
	case "rss":
		return &agentError{Code: "mcp.server.rss", Message: fmt.Sprintf("%s was over its RSS cap and was killed", a.name)}
	case "timeout":
		return &agentError{Code: "mcp.server.timeout", Message: fmt.Sprintf("%s passed its timeout and was killed", a.name)}
	}
	return &agentError{
		Code:    "mcp.server.exit",
		Message: fmt.Sprintf("%s exited (exit code %d)", a.name, a.exitCode),
	}
}

func (a *agent) readLoop(gen int, r io.Reader) {
	br := bufio.NewReaderSize(r, 64*1024)
	for {
		line, err := br.ReadBytes('\n')
		if t := bytes.TrimSpace(line); len(t) > 0 {
			a.dispatch(gen, t)
		}
		if err != nil {
			return
		}
	}
}

func (a *agent) dispatch(gen int, line []byte) {
	var m rpcMsg
	if err := json.Unmarshal(line, &m); err != nil {
		a.sup.logf("supervisor: %s: non-JSON line on stdout: %.120s", a.name, line)
		return
	}
	if m.Method == "" {
		// A response to one of our requests.
		if m.ID == nil {
			return
		}
		var id int64
		if json.Unmarshal(*m.ID, &id) != nil {
			return
		}
		a.mu.Lock()
		ch := a.waiters[id]
		a.mu.Unlock()
		if ch != nil {
			select {
			case ch <- &m:
			default:
			}
		}
		return
	}
	if m.ID == nil {
		// A notification from the child reaches the client unchanged.
		a.sup.forward(line)
		return
	}
	// A server→client request (sampling, roots): this supervisor has no
	// answers, so say so instead of leaving the child waiting.
	_ = a.send(map[string]any{
		"jsonrpc": "2.0",
		"id":      m.ID,
		"error":   map[string]any{"code": -32601, "message": "aetox-rt supervisor does not answer server requests"},
	})
}

func (a *agent) waitLoop(gen int, cmd *exec.Cmd) {
	err := cmd.Wait()
	a.mu.Lock()
	if a.gen != gen {
		a.mu.Unlock()
		return
	}
	if cmd.ProcessState != nil {
		a.exitCode = cmd.ProcessState.ExitCode()
	}
	done := a.done
	why := a.killWhy
	if a.samp != nil {
		if p := a.samp.Peak(); p > a.peak {
			a.peak = p
		}
		a.samp.Stop()
		a.samp = nil
	}
	a.stdin = nil
	state := a.state
	a.mu.Unlock()
	close(done)
	if state == "failed" {
		return
	}
	a.onExit(gen, why, err)
}

// onExit applies the restart policy: restart while the budget lasts, then mark
// the server failed with mcp.server.capped and leave the others alone.
func (a *agent) onExit(gen int, why string, err error) {
	if a.sup.closing.Load() {
		return
	}
	a.mu.Lock()
	if a.gen != gen || a.state == "failed" {
		a.mu.Unlock()
		return
	}
	restarts, max := a.restarts, a.cfg.Restart.Max
	backoff := a.cfg.Restart.BackoffMS
	a.mu.Unlock()

	if why != "" {
		a.sup.kills.Add(1)
	}
	if restarts >= max {
		a.markFailed("mcp.server.capped")
		return
	}
	a.mu.Lock()
	a.restarts++
	attempt := a.restarts
	a.mu.Unlock()
	a.sup.restarts.Add(1)
	msg := ""
	if err != nil {
		msg = ": " + err.Error()
	}
	a.sup.logf("supervisor: %s: exited%s; restart %d/%d in %d ms", a.name, msg, attempt, max, backoff)
	time.Sleep(time.Duration(backoff) * time.Millisecond)
	if a.sup.closing.Load() {
		return
	}
	if err := a.start(); err != nil {
		a.markFailed("mcp.server.start")
	}
}

func (a *agent) markFailed(code string) {
	a.mu.Lock()
	if a.state == "failed" {
		a.mu.Unlock()
		return
	}
	a.state = "failed"
	a.code = code
	cmd := a.cmd
	a.mu.Unlock()
	if cmd != nil {
		killTree(cmd)
	}
	a.sup.logf("supervisor: %s: failed (%s)", a.name, code)
}

func (a *agent) watchRSS(gen int, s *rtd.Sampler, done chan struct{}) {
	select {
	case <-done:
		return
	default:
	}
	select {
	case <-done:
		return
	case rss := <-s.Trip():
		a.mu.Lock()
		if a.gen != gen || a.state == "failed" {
			a.mu.Unlock()
			return
		}
		a.killWhy = "rss"
		cmd := a.cmd
		a.mu.Unlock()
		// Freeze the peak at the reading that made the decision: the sampler
		// would otherwise record the kill's own tail (on Windows, taskkill
		// start-up was long enough for a fixture to add a gigabyte).
		s.Stop()
		a.sup.auditKill(a.name, "rss")
		a.sup.logf("supervisor: %s: over its %d MB RSS cap (%d MB), killing the tree",
			a.name, a.cfg.Limits.RSSMB, rss>>20)
		killTree(cmd)
	}
}

// callTool proxies one tools/call and waits for the child's answer.
func (a *agent) callTool(tool string, args json.RawMessage) (*rpcMsg, *agentError) {
	a.mu.Lock()
	state, code, gen := a.state, a.code, a.gen
	timeout := time.Duration(a.cfg.Limits.TimeoutMS) * time.Millisecond
	a.mu.Unlock()
	switch state {
	case "failed":
		if code == "" {
			code = "mcp.server.capped"
		}
		return nil, &agentError{Code: code, Message: a.name + " is marked failed (" + code + ")"}
	case "starting":
		return nil, &agentError{Code: "mcp.server.starting", Message: a.name + " is starting"}
	}
	params := map[string]any{"name": tool, "arguments": args}
	res, err := a.request(gen, "tools/call", params, timeout)
	if err != nil {
		var ae *agentError
		if errors.As(err, &ae) {
			if ae.Code == "mcp.server.timeout" {
				a.killFor("timeout")
			}
			return nil, ae
		}
		return nil, &agentError{Code: "mcp.server.exit", Message: err.Error()}
	}
	return res, nil
}

// killFor stops a server that ran past its own limit, with the same audit line
// an RSS kill writes.
func (a *agent) killFor(why string) {
	a.mu.Lock()
	if a.state == "failed" {
		a.mu.Unlock()
		return
	}
	a.killWhy = why
	cmd := a.cmd
	a.mu.Unlock()
	a.sup.auditKill(a.name, why)
	killTree(cmd)
}

func (a *agent) stop() {
	a.mu.Lock()
	cmd := a.cmd
	done := a.done
	a.mu.Unlock()
	if cmd == nil {
		return
	}
	killTree(cmd)
	if done != nil {
		select {
		case <-time.After(2 * time.Second):
		case <-done:
		}
	}
}

// peakRSS folds the highest resident set this server reached into the total.
func (a *agent) peakRSS() int64 {
	a.mu.Lock()
	defer a.mu.Unlock()
	p := a.peak
	if a.samp != nil {
		if q := a.samp.Peak(); q > p {
			p = q
		}
	}
	return p
}

// prefixWriter puts a server's stderr lines under its name, so one log file
// says which server a line belongs to.
type prefixWriter struct {
	w      io.Writer
	prefix string
	mu     sync.Mutex
	buf    []byte
}

func (p *prefixWriter) Write(b []byte) (int, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.buf = append(p.buf, b...)
	for {
		i := bytes.IndexByte(p.buf, '\n')
		if i < 0 {
			break
		}
		line := bytes.TrimRight(p.buf[:i], "\r")
		fmt.Fprintf(p.w, "%s%s\n", p.prefix, line)
		p.buf = p.buf[i+1:]
	}
	return len(b), nil
}
