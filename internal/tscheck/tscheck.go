// Package tscheck runs the project's TypeScript compiler over the project and
// reports its diagnostics. The compiler runs as an ordinary runtime job: it is
// JavaScript from the store, it reads the project through the fs grant, and the
// runner never links the compiler into itself.
package tscheck

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/runner"
)

// driver is the script the host runs. It is a module so it can import the
// compiler the way any project file would.
const driver = `import ts from 'typescript'

const cfgPath = process.argv[process.argv.length - 1]
const read = (p) => ts.sys.readFile(p)
const cfg = ts.readConfigFile(cfgPath, read)
if (cfg.error) {
  console.log(JSON.stringify({ errors: 1, first: [ts.flattenDiagnosticMessageText(cfg.error.messageText, ' ')] }))
} else {
  const parsed = ts.parseJsonConfigFileContent(cfg.config, ts.sys, process.cwd())
  const program = ts.createProgram(parsed.fileNames, parsed.options)
  const diags = ts.getPreEmitDiagnostics(program)
  const first = diags.slice(0, 30).map((d) => {
    const where = d.file ? d.file.fileName + ':' + (d.file.getLineAndCharacterOfPosition(d.start).line + 1) : ''
    return (where ? where + ' ' : '') + ts.flattenDiagnosticMessageText(d.messageText, ' ')
  })
  console.log(JSON.stringify({ errors: diags.length, files: parsed.fileNames.length, first: first }))
}
`

// Result is what the compiler said.
type Result struct {
	Errors int      `json:"errors"`
	Files  int      `json:"files"`
	First  []string `json:"first"`
}

// Run compiles the project's tsconfig as one job. root is the project, so the
// job's fs grant is the project and the compiler can read nothing else.
func Run(rtdPath, root, config string, timeout time.Duration) (Result, error) {
	if timeout <= 0 {
		timeout = 300 * time.Second
	}
	tmp := filepath.Join(root, ".aetox-rt", "tmp", "check")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return Result{}, err
	}
	drv := filepath.Join(tmp, "tscheck.mjs")
	if err := os.WriteFile(drv, []byte(driver), 0o644); err != nil {
		return Result{}, err
	}
	cfg := config
	if cfg == "" {
		cfg = filepath.Join(root, "tsconfig.json")
	}
	if !filepath.IsAbs(cfg) {
		cfg = filepath.Join(root, cfg)
	}
	if _, err := os.Stat(cfg); err != nil {
		return Result{}, fmt.Errorf("no tsconfig at %s", cfg)
	}

	var out []string
	rn := runner.New(runner.Options{
		RtdPath:  rtdPath,
		Cwd:      root,
		Timeout:  timeout,
		HeapMB:   1024,
		AllowFS:  []string{root},
		AllowEnv: []string{"PATH"},
		OnEvent: func(line []byte) {
			var ev protocol.Event
			if json.Unmarshal(line, &ev) == nil && ev.Ev == "out" {
				out = append(out, ev.Text)
			}
		},
	})
	term := rn.Job(drv, []string{cfg})
	rn.Close()

	switch term.Ev {
	case "job.result":
	case "job.error":
		return Result{}, fmt.Errorf("typescript: %s", term.Message)
	case "job.killed":
		return Result{}, fmt.Errorf("typescript: killed (%s) — a project this size may need a longer --timeout", term.Reason)
	default:
		return Result{}, fmt.Errorf("typescript: %s", term.Internal)
	}
	if len(out) == 0 {
		return Result{}, fmt.Errorf("typescript: the compiler printed no result")
	}
	var res Result
	if err := json.Unmarshal([]byte(out[len(out)-1]), &res); err != nil {
		return Result{}, fmt.Errorf("typescript result: %w", err)
	}
	return res, nil
}
