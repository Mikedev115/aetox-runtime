package mcpserver

import "github.com/aetox/aetox-runtime/internal/protocol"

// Runtime is the string every result carries: the same one `aetox-rt run`
// prints, so a log says who ran the file (docs/A1-TOOL-CONTRACT.md §4).
const Runtime = "aetox-rt 0.1.0"

func runtimeTag() string { return Runtime }

// Failure is the A1 §1 failure object. Code is what the screen branches on
// (§3); Reason is filled for `killed` so the screen can say which limit was
// hit without parsing English.
type Failure struct {
	Code        string        `json:"code"`
	Message     string        `json:"message,omitempty"`
	Loc         *protocol.Loc `json:"loc,omitempty"`
	API         string        `json:"api,omitempty"`
	Alternative string        `json:"alternative,omitempty"`
	Reason      string        `json:"reason,omitempty"`
}

// Result is the one object the model gets back: {ok, ms, runtime, stdout,
// stderr, failure} exactly as docs/A1-TOOL-CONTRACT.md §1 writes it.
type Result struct {
	OK      bool     `json:"ok"`
	MS      int64    `json:"ms"`
	Runtime string   `json:"runtime"`
	Stdout  string   `json:"stdout"`
	Stderr  string   `json:"stderr"`
	Failure *Failure `json:"failure"`
}

// toolName is the one tool this server exposes.
const toolName = "run_js"

// toolDescription is what an agent reads before calling it: the flags, in the
// runtime's own words, and the one thing the tool cannot do.
const toolDescription = `Run a JavaScript or TypeScript file on the Aetox runtime and return its output.

The result is one object: {ok, ms, runtime, stdout, stderr, failure}. A program
that exits non-zero is a completed call with ok:false; failure carries the
runtime's own code (unimplemented:<module>, denied: <kind> <target>,
unsupported-syntax:<what>, module:not-found) and, when the host killed the job,
code "killed" with a reason (timeout | rss | heap).

Nothing is granted unless allow_fs / allow_net / allow_env name it. The job
cannot read process.env names that allow_env does not list.`

// toolSchema is the JSON Schema of docs/A1-TOOL-CONTRACT.md §1, parameter for
// parameter: the runtime's own flags, so the tool cannot drift from the CLI.
func toolSchema() map[string]any {
	return map[string]any{
		"type": "object",
		"properties": map[string]any{
			"entry": map[string]any{
				"type":        "string",
				"description": "The file to run, relative to the project root.",
			},
			"args": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "process.argv.slice(2), exactly as node.",
			},
			"timeout_ms": map[string]any{
				"type":        "number",
				"default":     30000,
				"description": "Per-job wall limit in milliseconds; the host kills the job, not the process.",
			},
			"max_heap_mb": map[string]any{
				"type":        "number",
				"default":     64,
				"description": "Per-isolate V8 heap cap in MB.",
			},
			"allow_fs": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "Directories the job may read and write.",
			},
			"allow_net": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "host[:port] the job may reach.",
			},
			"allow_env": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "Environment names the job may read.",
			},
			"cwd": map[string]any{
				"type":        "string",
				"description": "Project root for this call; defaults to the server's own working directory.",
			},
		},
		"required":             []string{"entry"},
		"additionalProperties": false,
	}
}

// tool is tools/list's one entry.
func tool() map[string]any {
	return map[string]any{
		"name":        toolName,
		"description": toolDescription,
		"inputSchema": toolSchema(),
	}
}
