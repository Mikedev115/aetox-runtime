package mcpsupervisor

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/aetox/aetox-runtime/internal/audit"
)

// Supervisor is the one MCP server an agent connects to, made of the servers in
// aetox-mcp.json. It answers initialize itself and proxies everything else, so
// a failing server cannot take the connection down with it.
type Supervisor struct {
	cfg       *Config
	names     []string
	agents    map[string]*agent
	auditPath string
	logw      io.Writer

	closing  atomic.Bool
	kills    atomic.Int64
	restarts atomic.Int64

	out io.Writer
	wmu sync.Mutex
}

// New builds a supervisor. auditPath, when set, receives one line per kill the
// supervisor decides on: {"kind":"mcp","target":…,"decision":"kill","rule":…}.
func New(cfg *Config, auditPath string, logw io.Writer) *Supervisor {
	if logw == nil {
		logw = os.Stderr
	}
	s := &Supervisor{cfg: cfg, names: cfg.Names(), agents: map[string]*agent{}, auditPath: auditPath, logw: logw}
	for _, name := range s.names {
		s.agents[name] = newAgent(s, name, cfg.Servers[name])
	}
	return s
}

func (s *Supervisor) logf(format string, a ...any) {
	fmt.Fprintf(s.logw, format+"\n", a...)
}

// auditKill writes the supervisor's own decision line. It is the same file the
// hosts write their grant decisions to, with "kind":"mcp" saying who decided.
func (s *Supervisor) auditKill(target, rule string) {
	if s.auditPath == "" {
		return
	}
	line := map[string]any{"kind": "mcp", "target": target, "decision": "kill", "rule": rule}
	if err := audit.Append(s.auditPath, line); err != nil {
		s.logf("supervisor: audit %s: %v", s.auditPath, err)
	}
}

func (s *Supervisor) forward(line []byte) {
	s.wmu.Lock()
	defer s.wmu.Unlock()
	s.out.Write(line)
	s.out.Write([]byte("\n"))
}

func (s *Supervisor) reply(id *json.RawMessage, result any) {
	b, err := json.Marshal(struct {
		JSONRPC string           `json:"jsonrpc"`
		ID      *json.RawMessage `json:"id"`
		Result  any              `json:"result"`
	}{"2.0", id, result})
	if err != nil {
		return
	}
	s.forward(b)
}

func (s *Supervisor) replyRaw(id *json.RawMessage, result json.RawMessage) {
	b, err := json.Marshal(struct {
		JSONRPC string           `json:"jsonrpc"`
		ID      *json.RawMessage `json:"id"`
		Result  json.RawMessage  `json:"result"`
	}{"2.0", id, result})
	if err != nil {
		return
	}
	s.forward(b)
}

func (s *Supervisor) replyErr(id *json.RawMessage, code int, msg string) {
	b, err := json.Marshal(struct {
		JSONRPC string           `json:"jsonrpc"`
		ID      *json.RawMessage `json:"id"`
		Error   *rpcError        `json:"error"`
	}{"2.0", id, &rpcError{Code: code, Message: msg}})
	if err != nil {
		return
	}
	s.forward(b)
}

// Run starts every server, serves the client until stdin closes, then stops
// them and prints the numbers the gate reads.
func (s *Supervisor) Run(in io.Reader, out io.Writer) error {
	s.out = out
	for _, name := range s.names {
		a := s.agents[name]
		if err := a.start(); err != nil {
			a.markFailed("mcp.server.start")
		}
	}
	br := bufio.NewReaderSize(in, 64*1024)
	for {
		line, err := br.ReadBytes('\n')
		if t := bytes.TrimSpace(line); len(t) > 0 {
			s.handle(t)
		}
		if err != nil {
			break
		}
	}
	s.closing.Store(true)
	for _, name := range s.names {
		s.agents[name].stop()
	}
	s.summary()
	return nil
}

func (s *Supervisor) handle(line []byte) {
	var in rpcMsg
	if err := json.Unmarshal(line, &in); err != nil {
		s.replyErr(nil, -32700, "parse error: "+err.Error())
		return
	}
	notification := in.ID == nil
	switch in.Method {
	case "initialize":
		version := "2024-11-05"
		var p struct {
			ProtocolVersion string `json:"protocolVersion"`
		}
		if len(in.Params) > 0 && json.Unmarshal(in.Params, &p) == nil && p.ProtocolVersion != "" {
			version = p.ProtocolVersion
		}
		s.reply(in.ID, map[string]any{
			"protocolVersion": version,
			"capabilities":    map[string]any{"tools": map[string]any{}},
			"serverInfo":      map[string]any{"name": "aetox-supervisor", "version": "0.2.0"},
		})
	case "notifications/initialized", "initialized":
	case "ping":
		s.reply(in.ID, map[string]any{})
	case "tools/list":
		s.reply(in.ID, map[string]any{"tools": s.tools()})
	case "tools/call":
		if notification {
			return
		}
		s.toolsCall(in.ID, in.Params)
	case "":
		if !notification {
			s.replyErr(in.ID, -32600, "invalid request: no method")
		}
	default:
		if !notification {
			s.replyErr(in.ID, -32601, "method not found: "+in.Method)
		}
	}
}

// tools is every live server's tools, namespaced `<server>__<tool>`.
func (s *Supervisor) tools() []any {
	out := []any{}
	for _, name := range s.names {
		a := s.agents[name]
		a.mu.Lock()
		state := a.state
		list := a.tools
		a.mu.Unlock()
		if state != "ready" {
			continue
		}
		for _, t := range list {
			tn, _ := t["name"].(string)
			cp := make(map[string]any, len(t))
			for k, v := range t {
				cp[k] = v
			}
			cp["name"] = name + "__" + tn
			out = append(out, cp)
		}
	}
	return out
}

func (s *Supervisor) toolsCall(id *json.RawMessage, params json.RawMessage) {
	var p struct {
		Name      string          `json:"name"`
		Arguments json.RawMessage `json:"arguments"`
	}
	if err := json.Unmarshal(params, &p); err != nil {
		s.replyErr(id, -32602, "invalid params: "+err.Error())
		return
	}
	i := strings.Index(p.Name, "__")
	if i <= 0 || i+2 >= len(p.Name) {
		s.replyErr(id, -32602, "unknown tool: "+p.Name)
		return
	}
	server, tool := p.Name[:i], p.Name[i+2:]
	a := s.agents[server]
	if a == nil {
		s.replyErr(id, -32602, "unknown tool: "+p.Name)
		return
	}
	res, ae := a.callTool(tool, p.Arguments)
	if ae != nil {
		s.logf("supervisor: %s: %s", p.Name, ae.Code)
		text, _ := json.Marshal(map[string]any{"code": ae.Code, "message": ae.Message})
		s.reply(id, map[string]any{
			"content": []any{map[string]any{"type": "text", "text": string(text)}},
			"isError": true,
		})
		return
	}
	if res.Error != nil {
		s.replyErr(id, res.Error.Code, res.Error.Message)
		return
	}
	s.replyRaw(id, res.Result)
}

// summary is the evidence line: what the supervisor killed, restarted and
// spent, in MB, at the end of the session.
func (s *Supervisor) summary() {
	var totalMB int64
	var parts []string
	failed := 0
	for _, name := range s.names {
		a := s.agents[name]
		p := a.peakRSS()
		totalMB += p >> 20
		parts = append(parts, fmt.Sprintf("%s:%d", name, p>>20))
		a.mu.Lock()
		if a.state == "failed" {
			failed++
		}
		a.mu.Unlock()
	}
	tools := len(s.tools())
	s.logf("supervisor: servers=%d tools=%d kills=%d restarts=%d failed=%d rss_peak_mb=%s total_peak_mb=%d",
		len(s.names), tools, s.kills.Load(), s.restarts.Load(), failed, strings.Join(parts, ","), totalMB)
}
