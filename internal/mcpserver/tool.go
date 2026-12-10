package mcpserver

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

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

// ToolResult is the one object the session's other three tools answer with:
// {ok, lane, ms, rss_peak, digest, failure} (docs/A1-TOOL-CONTRACT.md §6).
// Lane is "isolate" for a job the runtime's own host ran and "node" for a job
// the system Node ran; digest is the text a model reads — counts, the first
// failure in full, the rest one line each. run_js's Result is untouched.
type ToolResult struct {
	OK      bool     `json:"ok"`
	Lane    string   `json:"lane"`
	MS      int64    `json:"ms"`
	RSSPeak int64    `json:"rss_peak"`
	Digest  string   `json:"digest"`
	Failure *Failure `json:"failure"`
}

// toolDef is one entry of tools/list: the name a call selects, the description
// an agent reads before calling it, and the JSON Schema of its arguments.
type toolDef struct {
	Name        string
	Description string
	Schema      func() map[string]any
}

// toolDefs is every tool this session exposes. run_js is §1's and is exactly
// what it was; the other three are §6.
func toolDefs() []toolDef {
	return []toolDef{
		{Name: toolName, Description: toolDescription, Schema: toolSchema},
		{Name: runTestsName, Description: runTestsDescription, Schema: runTestsSchema},
		{Name: runBuildName, Description: runBuildDescription, Schema: runBuildSchema},
		{Name: runNodeName, Description: runNodeDescription, Schema: runNodeSchema},
	}
}

// toolsList is tools/list's answer: one entry per toolDef.
func toolsList() []any {
	defs := toolDefs()
	out := make([]any, 0, len(defs))
	for _, d := range defs {
		out = append(out, map[string]any{
			"name":        d.Name,
			"description": d.Description,
			"inputSchema": d.Schema(),
		})
	}
	return out
}

// knownTool reports whether name selects one of toolDefs.
func knownTool(name string) bool {
	for _, d := range toolDefs() {
		if d.Name == name {
			return true
		}
	}
	return false
}

// The three tools §6 adds, and the lane each one's work runs in.
const (
	runTestsName = "run_tests"
	runBuildName = "run_build"
	runNodeName  = "run_node"

	laneIsolate = "isolate"
	laneNode    = "node"
)

// runTestsDescription is what an agent reads before calling run_tests.
const runTestsDescription = `Run a directory of test files on the Aetox runtime and return one object: {ok, lane, ms, rss_peak, digest, failure}.

dir is resolved against the session's project root. Every .ts/.mts/.js/.mjs file under it runs on one host (lane "isolate"), each in its own isolate: a file that imports 'vitest' reports its tests, and a plain module that runs without throwing counts as one pass. include keeps only the files whose basename matches a glob, e.g. "*.test.ts".

digest is what to read: "<passed> passed, <failed> failed" on the first line, the first failure in full with five source lines around it, then one line per remaining failure. ok is false when anything failed; a call the session's grants refuse answers ok:false with a failure whose code starts "denied: fs " and names the directories allowed.

fs comes from the session's --allow-fs only: allow_fs may narrow that ceiling for this call, and nothing in the call widens it.`

// runTestsSchema is §6's run_tests.
func runTestsSchema() map[string]any {
	return map[string]any{
		"type": "object",
		"properties": map[string]any{
			"dir": map[string]any{
				"type":        "string",
				"description": "The test directory, resolved against the session's project root.",
			},
			"include": map[string]any{
				"type":        "string",
				"description": "Only run files whose basename matches this glob, e.g. '*.test.ts'.",
			},
			"timeout_ms": map[string]any{
				"type":        "number",
				"default":     120000,
				"description": "Wall limit for one test file in milliseconds.",
			},
			"allow_fs": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "Directories this call may read, narrowing the session's --allow-fs.",
			},
			"allow_net": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "host[:port] this call may reach, narrowing the session's --allow-net.",
			},
			"allow_env": map[string]any{
				"type":        "array",
				"items":       map[string]any{"type": "string"},
				"default":     []string{},
				"description": "Environment names this call may read, narrowing the session's --allow-env.",
			},
		},
		"required":             []string{"dir"},
		"additionalProperties": false,
	}
}

// runBuildDescription is what an agent reads before calling run_build.
const runBuildDescription = `Build a web project on the Aetox runtime and return one object: {ok, lane, ms, rss_peak, digest, failure}.

dir is the project root, resolved against the session's: it holds the *.html entry points, and every module those pages name is bundled (TypeScript, .svelte, CSS and asset imports included). out is the output directory, relative to the project (default "dist"); minify squeezes the bundles. The build runs in-process — lane "isolate".

digest names how many pages were built and where they went, and when the build failed it carries the compiler's own error with five source lines around it. A build that could not run is ok:false with failure.code "build" or "denied: fs ...".

fs comes from the session's --allow-fs only; nothing in a call widens it.`

// runBuildSchema is §6's run_build.
func runBuildSchema() map[string]any {
	return map[string]any{
		"type": "object",
		"properties": map[string]any{
			"dir": map[string]any{
				"type":        "string",
				"description": "The project root holding the entry *.html files, resolved against the session's.",
			},
			"out": map[string]any{
				"type":        "string",
				"default":     "dist",
				"description": "Output directory, relative to the project.",
			},
			"minify": map[string]any{
				"type":        "boolean",
				"default":     false,
				"description": "Minify the output.",
			},
		},
		"required":             []string{"dir"},
		"additionalProperties": false,
	}
}

// runNodeDescription is what an agent reads before calling run_node.
const runNodeDescription = `Run a file on the system Node and return one object: {ok, lane, ms, rss_peak, digest, failure}.

entry is resolved against cwd (default: the session's project root) and started as "node <entry> <args...>"; lane is "node". It is the escape hatch for what the runtime does not implement, so it has no grants of its own — node runs with the machine's own permissions, not the session's.

A run past timeout_ms (default 30000) is killed and answers code "killed" with reason "timeout"; one past max_rss_mb (default 256) is killed with reason "rss". digest holds the exit line, the program's own output and, on failure, the error with five source lines around it.`

// runNodeSchema is §6's run_node.
func runNodeSchema() map[string]any {
	return map[string]any{
		"type": "object",
		"properties": map[string]any{
			"entry": map[string]any{
				"type":        "string",
				"description": "The file to run, resolved against cwd.",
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
				"description": "Wall limit in milliseconds; past it the process is killed.",
			},
			"max_rss_mb": map[string]any{
				"type":        "number",
				"default":     256,
				"description": "Resident-set limit in MB; past it the process is killed with reason rss.",
			},
			"cwd": map[string]any{
				"type":        "string",
				"description": "Working directory for this call; defaults to the session's project root.",
			},
		},
		"required":             []string{"entry"},
		"additionalProperties": false,
	}
}

// projectRoot is the directory every relative path in a call resolves against:
// the session's --cwd, else where the server was started.
func (s *Server) projectRoot() string {
	if s.opts.Cwd != "" {
		return s.opts.Cwd
	}
	wd, err := os.Getwd()
	if err != nil {
		return "."
	}
	return wd
}

// resolvePath joins a call's path to base unless it is absolute.
func resolvePath(base, p string) string {
	if p == "" || filepath.IsAbs(p) {
		return filepath.Clean(p)
	}
	return filepath.Clean(filepath.Join(base, p))
}

// grantsFail checks one call's fs against the session's ceiling. The session's
// --allow-fs is the most a call may use: allow_fs narrows it, never widens it,
// and a session with no fs grant lets no call add one.
func (s *Server) grantsFail(target string, call []string) *Failure {
	ceiling := s.opts.AllowFS
	effective := narrow(call, ceiling)
	if underDir(target, effective) {
		return nil
	}
	allowed := strings.Join(effective, ", ")
	if allowed == "" {
		allowed = "none"
	}
	return &Failure{
		Code:    "denied: fs " + target + " (allowed: " + allowed + ")",
		Message: "the session grants fs to " + allowed + ", and this call asked for " + target,
	}
}

// narrow keeps the call's grants the ceiling covers; an empty call list means
// the ceiling itself, which is what an unqualified call uses.
func narrow(call, ceiling []string) []string {
	if len(call) == 0 {
		return ceiling
	}
	out := make([]string, 0, len(call))
	for _, c := range call {
		if underDir(c, ceiling) {
			out = append(out, c)
		}
	}
	return out
}

// underDir reports whether target is one of dirs or sits inside one. "*" is
// every path. Windows compares case-insensitively, as the volume does.
func underDir(target string, dirs []string) bool {
	for _, d := range dirs {
		if d == "*" {
			return true
		}
		if d == "" {
			continue
		}
		t, dd := filepath.Clean(target), filepath.Clean(d)
		if runtime.GOOS == "windows" {
			t, dd = strings.ToLower(t), strings.ToLower(dd)
		}
		if t == dd {
			return true
		}
		if r, err := filepath.Rel(dd, t); err == nil && r != "." && r != ".." &&
			!strings.HasPrefix(r, ".."+string(filepath.Separator)) {
			return true
		}
	}
	return false
}

// relTo is how a digest names a file: relative to the project root when it is
// under it, else the path as it came.
func relTo(base, p string) string {
	r, err := filepath.Rel(base, p)
	if err != nil || strings.HasPrefix(r, "..") {
		return p
	}
	return r
}
