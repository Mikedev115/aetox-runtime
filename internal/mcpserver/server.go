// Package mcpserver serves the Model Context Protocol over stdio: newline-
// delimited JSON-RPC 2.0, four tools — run_js (parameters and result are
// docs/A1-TOOL-CONTRACT.md §1) and run_tests, run_build and run_node (§6).
//
// One aetox-rtd host is started per session, by the first tool call: a session
// pays V8's startup once, and a job that leaves the host unhealthy is replaced
// on the next call (internal/mcpserver/session.go).
package mcpserver

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

// Version is this server's own version in serverInfo.
const Version = "0.2.0"

// ProtocolVersion is what initialize answers when the client names none.
const ProtocolVersion = "2024-11-05"

// Options configure the server.
type Options struct {
	RtdPath  string
	Cwd      string
	Audit    string
	AllowFS  []string
	AllowNet []string
	AllowEnv []string
	// Stateful is what every job.start carries: true keeps one realm for the
	// session, false builds an isolate per call. Nil sends nothing, which is
	// what the one-job commands want.
	Stateful *bool
	// Log receives human lines; stdout belongs to JSON-RPC. Defaults to stderr.
	Log io.Writer
}

// Server is one MCP session on stdio.
type Server struct {
	opts Options
	out  io.Writer
	sess *Session
}

// New builds a server. Nothing is spawned until the first tool call.
func New(opts Options) *Server {
	if opts.Log == nil {
		opts.Log = os.Stderr
	}
	s := &Server{opts: opts}
	s.sess = &Session{
		RtdPath:  opts.RtdPath,
		Cwd:      opts.Cwd,
		Audit:    opts.Audit,
		Allow:    allowOf(opts.AllowFS, opts.AllowNet, opts.AllowEnv),
		Stateful: opts.Stateful,
		Log: func(format string, a ...any) {
			fmt.Fprintf(opts.Log, format+"\n", a...)
		},
	}
	return s
}

func allowOf(fs, net, env []string) protocol.Allow {
	return protocol.Allow{FS: fs, Net: net, Env: env}
}

// rpcIn is one line from the client.
type rpcIn struct {
	JSONRPC string           `json:"jsonrpc"`
	ID      *json.RawMessage `json:"id"`
	Method  string           `json:"method"`
	Params  json.RawMessage  `json:"params"`
}

type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type rpcOut struct {
	JSONRPC string           `json:"jsonrpc"`
	ID      *json.RawMessage `json:"id"`
	Result  any              `json:"result,omitempty"`
	Error   *rpcError        `json:"error,omitempty"`
}

// Serve reads requests until EOF and closes the host it started.
func (s *Server) Serve(in io.Reader, out io.Writer) error {
	s.out = out
	br := bufio.NewReaderSize(in, 64*1024)
	for {
		line, err := br.ReadBytes('\n')
		if t := bytes.TrimSpace(line); len(t) > 0 {
			s.handle(t)
		}
		if err != nil {
			if err != io.EOF {
				s.sess.Close()
				return err
			}
			break
		}
	}
	s.sess.Close()
	return nil
}

func (s *Server) reply(id *json.RawMessage, result any) {
	b, err := json.Marshal(rpcOut{JSONRPC: "2.0", ID: id, Result: result})
	if err != nil {
		fmt.Fprintf(s.opts.Log, "aetox-rt: mcp: encode reply: %v\n", err)
		return
	}
	s.out.Write(append(b, '\n'))
}

func (s *Server) replyErr(id *json.RawMessage, code int, msg string) {
	b, err := json.Marshal(rpcOut{JSONRPC: "2.0", ID: id, Error: &rpcError{Code: code, Message: msg}})
	if err != nil {
		return
	}
	s.out.Write(append(b, '\n'))
}

func (s *Server) handle(line []byte) {
	var in rpcIn
	if err := json.Unmarshal(line, &in); err != nil {
		s.replyErr(nil, -32700, "parse error: "+err.Error())
		return
	}
	// A notification (no id) is answered by nothing, whatever the method.
	notification := in.ID == nil
	switch in.Method {
	case "initialize":
		s.reply(in.ID, s.initialize(in.Params))
	case "notifications/initialized", "initialized":
		// The client says it is ready; nothing to do.
	case "ping":
		s.reply(in.ID, map[string]any{})
	case "tools/list":
		s.reply(in.ID, map[string]any{"tools": toolsList()})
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

func (s *Server) initialize(params json.RawMessage) map[string]any {
	version := ProtocolVersion
	var p struct {
		ProtocolVersion string `json:"protocolVersion"`
	}
	if len(params) > 0 && json.Unmarshal(params, &p) == nil && p.ProtocolVersion != "" {
		// Answer with the version the client asked for: this server speaks the
		// subset both revisions share (tools over stdio).
		version = p.ProtocolVersion
	}
	return map[string]any{
		"protocolVersion": version,
		"capabilities":    map[string]any{"tools": map[string]any{}},
		"serverInfo":      map[string]any{"name": "aetox-rt", "version": Version},
	}
}

type toolCallParams struct {
	Name      string          `json:"name"`
	Arguments json.RawMessage `json:"arguments"`
}

func (s *Server) toolsCall(id *json.RawMessage, params json.RawMessage) {
	var p toolCallParams
	if err := json.Unmarshal(params, &p); err != nil {
		s.replyErr(id, -32602, "invalid params: "+err.Error())
		return
	}
	if p.Name != toolName {
		if !knownTool(p.Name) {
			s.replyErr(id, -32602, "unknown tool: "+p.Name)
			return
		}
		s.toolsCallOther(id, p)
		return
	}
	var a struct {
		Entry     string   `json:"entry"`
		Args      []string `json:"args"`
		TimeoutMS int      `json:"timeout_ms"`
		MaxHeapMB int      `json:"max_heap_mb"`
		AllowFS   []string `json:"allow_fs"`
		AllowNet  []string `json:"allow_net"`
		AllowEnv  []string `json:"allow_env"`
		Cwd       string   `json:"cwd"`
	}
	if len(p.Arguments) > 0 {
		if err := json.Unmarshal(p.Arguments, &a); err != nil {
			s.replyErr(id, -32602, "invalid arguments: "+err.Error())
			return
		}
	}
	res, err := s.sess.Run(Call{
		Entry: a.Entry, Args: a.Args, TimeoutMS: a.TimeoutMS, MaxHeapMB: a.MaxHeapMB,
		AllowFS: a.AllowFS, AllowNet: a.AllowNet, AllowEnv: a.AllowEnv, Cwd: a.Cwd,
	})
	isError := false
	if err != nil {
		isError = true
		code, msg := "internal", err.Error()
		var re *RuntimeError
		if asRuntimeError(err, &re) {
			code, msg = re.Code, re.Message
		}
		res = &Result{OK: false, Runtime: Runtime, Failure: &Failure{Code: code, Message: msg}}
	}
	text, merr := json.Marshal(res)
	if merr != nil {
		s.replyErr(id, -32603, "encode result: "+merr.Error())
		return
	}
	s.reply(id, map[string]any{
		"content": []any{map[string]any{"type": "text", "text": string(text)}},
		"isError": isError,
	})
}

// toolsCallOther runs one of §6's tools: the arguments are decoded into the
// tool's own struct, the result is a ToolResult, and only a broken server is a
// protocol error — a call that went wrong is ok:false with a failure.
func (s *Server) toolsCallOther(id *json.RawMessage, p toolCallParams) {
	var run func() (*ToolResult, error)
	switch p.Name {
	case runTestsName:
		var a runTestsArgs
		if err := decodeArgs(p.Arguments, &a); err != nil {
			s.replyErr(id, -32602, "invalid arguments: "+err.Error())
			return
		}
		run = func() (*ToolResult, error) { return s.runTests(a) }
	case runBuildName:
		var a runBuildArgs
		if err := decodeArgs(p.Arguments, &a); err != nil {
			s.replyErr(id, -32602, "invalid arguments: "+err.Error())
			return
		}
		run = func() (*ToolResult, error) { return s.runBuild(a) }
	case runNodeName:
		var a runNodeArgs
		if err := decodeArgs(p.Arguments, &a); err != nil {
			s.replyErr(id, -32602, "invalid arguments: "+err.Error())
			return
		}
		run = func() (*ToolResult, error) { return s.runNode(a) }
	default:
		s.replyErr(id, -32602, "unknown tool: "+p.Name)
		return
	}

	res, err := run()
	isError := false
	if err != nil {
		isError = true
		code, msg := "internal", err.Error()
		var re *RuntimeError
		if asRuntimeError(err, &re) {
			code, msg = re.Code, re.Message
		}
		res = &ToolResult{Lane: laneIsolate, Failure: &Failure{Code: code, Message: msg}}
	}
	text, merr := json.Marshal(res)
	if merr != nil {
		s.replyErr(id, -32603, "encode result: "+merr.Error())
		return
	}
	s.reply(id, map[string]any{
		"content": []any{map[string]any{"type": "text", "text": string(text)}},
		"isError": isError,
	})
}

// decodeArgs reads a tool's arguments; no arguments at all is an empty struct,
// and a field the schema does not have is refused rather than ignored.
func decodeArgs(raw json.RawMessage, v any) error {
	if len(raw) == 0 || string(raw) == "null" {
		return nil
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	return dec.Decode(v)
}

// asRuntimeError is errors.As without the import in every caller.
func asRuntimeError(err error, out **RuntimeError) bool {
	for err != nil {
		if re, ok := err.(*RuntimeError); ok {
			*out = re
			return true
		}
		u, ok := err.(interface{ Unwrap() error })
		if !ok {
			return false
		}
		err = u.Unwrap()
	}
	return false
}

// Describe is the one-line human summary `aetox-rt mcp --help`-style callers
// print; it names the tools and the transport.
func Describe() string {
	return strings.TrimSpace("mcp: run_js, run_tests, run_build, run_node over stdio (" + ProtocolVersion + ")")
}
