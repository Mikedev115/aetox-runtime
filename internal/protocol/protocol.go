// Package protocol holds the v0 JSON-line message shapes shared with the
// aetox-rtd host. One JSON object per line over stdio; see docs/RUN-01.md §4.
package protocol

import (
	"encoding/json"
	"strconv"
	"strings"
)

// V is the protocol version this CLI speaks.
const V = 0

// Allow is the per-job permission grant.
type Allow struct {
	FS  []string `json:"fs"`
	Net []string `json:"net"`
	Env []string `json:"env"`
	Run []string `json:"run"`
	// Native names the .node addons the job may load, by path (a file or a
	// folder) or `*`. Loading one runs machine code in the host process, so
	// the fs grant that reads the bytes does not cover it.
	Native []string `json:"native"`
}

// Limits are the per-job caps; the host enforces both.
type Limits struct {
	HeapMB    int `json:"heap_mb"`
	TimeoutMS int `json:"timeout_ms"`
}

// Deterministic fixes the clock and the PRNG seed.
type Deterministic struct {
	ClockMS int64 `json:"clock_ms"`
	Seed    int64 `json:"seed"`
}

// Job is the body of a job.start operation.
type Job struct {
	Entry         string            `json:"entry"`
	Cwd           string            `json:"cwd"`
	Argv          []string          `json:"argv"`
	Env           map[string]string `json:"env"`
	Allow         Allow             `json:"allow"`
	Limits        Limits            `json:"limits"`
	Deterministic *Deterministic    `json:"deterministic,omitempty"`
	// Audit is the JSONL file the host writes one grant decision per line to
	// (docs/A1-TOOL-CONTRACT.md §2). Opened once per host process.
	Audit string `json:"audit,omitempty"`
	// Raw asks the host for the program's own bytes on fd 1/2 instead of one
	// event per line. The MCP tool and the JSON-line callers leave it false.
	Raw bool `json:"raw"`
	// Stateful asks the host to keep this job's realm — isolate, context and
	// module table — for the next job of the session. The MCP server sends it
	// on every job.start; `run`, `test` and `eval` leave it nil, which is how
	// "absent" stays absent on the wire and the host's own default decides.
	Stateful *bool `json:"stateful,omitempty"`
}

// StartOp starts one job.
type StartOp struct {
	V   int    `json:"v"`
	Op  string `json:"op"`
	ID  int    `json:"id"`
	Job Job    `json:"job"`
}

// CancelOp asks the host to stop one job.
type CancelOp struct {
	V  int    `json:"v"`
	Op string `json:"op"`
	ID int    `json:"id"`
}

// ShutdownOp asks the host to exit.
type ShutdownOp struct {
	V  int    `json:"v"`
	Op string `json:"op"`
}

// Num decodes a JSON number that may be written as an integer or a float.
// A host that reports "ms":12.4 must not break the CLI's line parsing.
type Num struct {
	Set bool
	I   int64
}

// UnmarshalJSON implements json.Unmarshaler.
func (n *Num) UnmarshalJSON(b []byte) error {
	s := strings.TrimSpace(string(b))
	if s == "" || s == "null" {
		return nil
	}
	f, err := strconv.ParseFloat(s, 64)
	if err != nil {
		return err
	}
	n.Set, n.I = true, int64(f)
	return nil
}

// MarshalJSON implements json.Marshaler.
func (n Num) MarshalJSON() ([]byte, error) {
	if !n.Set {
		return []byte("null"), nil
	}
	return []byte(strconv.FormatInt(n.I, 10)), nil
}

// Or returns the number, or d when the host did not send one.
func (n Num) Or(d int64) int64 {
	if n.Set {
		return n.I
	}
	return d
}

// Loc is a source location in the file the user wrote.
type Loc struct {
	File string `json:"file"`
	Line int    `json:"line"`
	Col  int    `json:"col"`
}

// Event is one line from the host. It is parse-only: lines this CLI generates
// are built by KilledLine and ErrorLine so their field order matches §4.
type Event struct {
	V          int    `json:"v"`
	Ev         string `json:"ev"`
	ID         int    `json:"id,omitempty"`
	Text       string `json:"text,omitempty"`
	OK         *bool  `json:"ok,omitempty"`
	MS         Num    `json:"ms"`
	PeakHeapMB Num    `json:"peak_heap_mb"`
	Code       string `json:"code,omitempty"`
	Message    string `json:"message,omitempty"`
	Loc        *Loc   `json:"loc,omitempty"`
	Reason     string `json:"reason,omitempty"`
	// API and Alternative carry A1's two "not here, use node" cases; a host
	// that does not send them leaves both empty.
	API         string `json:"api,omitempty"`
	Alternative string `json:"alternative,omitempty"`
}

// KilledLine renders a synthesized job.killed event.
func KilledLine(id int, reason string, ms int64) []byte {
	l := struct {
		V      int    `json:"v"`
		Ev     string `json:"ev"`
		ID     int    `json:"id"`
		Reason string `json:"reason"`
		MS     int64  `json:"ms"`
	}{V, "job.killed", id, reason, ms}
	b, err := json.Marshal(l)
	if err != nil {
		return []byte(`{"v":0,"ev":"job.killed","id":0,"reason":"internal","ms":0}`)
	}
	return b
}

// ErrorLine renders a synthesized job.error event.
func ErrorLine(id int, code, message string, ms int64) []byte {
	l := struct {
		V       int    `json:"v"`
		Ev      string `json:"ev"`
		ID      int    `json:"id"`
		Code    string `json:"code"`
		Message string `json:"message,omitempty"`
		MS      int64  `json:"ms"`
	}{V, "job.error", id, code, message, ms}
	b, err := json.Marshal(l)
	if err != nil {
		return []byte(`{"v":0,"ev":"job.error","id":0,"code":"internal","ms":0}`)
	}
	return b
}
