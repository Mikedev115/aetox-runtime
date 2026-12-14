package bundle

import (
	_ "embed"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/runner"
)

// transformDriver is the script the host runs: it imports svelte/compiler from
// the project's store and compiles one batch. It ships inside this binary so a
// build needs no file from the runtime's source tree at run time.
//
//go:embed transform.mjs
var transformDriver []byte

// SvelteSource is one svelte source to compile. File is the path the compiler
// sees in its warnings and in the source map. Kind is "module" for a rune
// module (*.svelte.ts / *.svelte.js), empty for a component.
type SvelteSource struct {
	File   string
	Source string
	Kind   string
	// Dev compiles the way vite-plugin-svelte does outside a production build.
	Dev bool
}

// SvelteOut is what the compiler said about one component.
type SvelteOut struct {
	File     string
	Code     string
	CSS      string
	Warnings []string
	Err      string
}

// Transform compiles a batch of components in one host job. svelte/compiler is
// resolved from the package store under storeRoot, so that project must have
// run `aetox-rt fetch` before a build can compile a component. workDir is where
// the batch file is written; it is granted, with the store, to the job.
func Transform(rtdPath, workDir, storeRoot string, batch []SvelteSource) ([]SvelteOut, error) {
	if len(batch) == 0 {
		return nil, nil
	}
	// A directory per call: esbuild loads components from several goroutines at
	// once, and one shared batch.json had one call reading while the next wrote
	// it — a JSON parse error naming a component that compiled fine.
	base := filepath.Join(workDir, ".aetox-rt", "tmp")
	if err := os.MkdirAll(base, 0o755); err != nil {
		return nil, err
	}
	tmp, err := os.MkdirTemp(base, "bundle-")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(tmp)
	driver := filepath.Join(tmp, "transform.mjs")
	if err := os.WriteFile(driver, transformDriver, 0o644); err != nil {
		return nil, err
	}

	type item struct {
		File   string `json:"file"`
		Source string `json:"source"`
		Kind   string `json:"kind,omitempty"`
		Dev    bool   `json:"dev,omitempty"`
	}
	items := make([]item, len(batch))
	for i, b := range batch {
		items[i] = item{File: b.File, Source: b.Source, Kind: b.Kind, Dev: b.Dev}
	}
	raw, err := json.Marshal(items)
	if err != nil {
		return nil, err
	}
	batchPath := filepath.Join(tmp, "batch.json")
	if err := os.WriteFile(batchPath, raw, 0o644); err != nil {
		return nil, err
	}

	var said []string
	grant := []string{workDir}
	if storeRoot != workDir {
		grant = append(grant, storeRoot)
	}
	if os.Getenv("AETOX_BUNDLE_DEBUG") != "" {
		fmt.Fprintf(os.Stderr, "transform: cwd=%q store=%q grant=%v files=%d\n", workDir, storeRoot, grant, len(batch))
	}
	rn := runner.New(runner.Options{
		RtdPath: rtdPath,
		Cwd:     storeRoot,
		// A batch of 250 components pays the compiler's own load once and then
		// compiles; 120 s was not enough when the machine was busy with another
		// build, and a timeout kills the whole build rather than one component.
		Timeout: 300 * time.Second,
		HeapMB:  512,
		AllowFS: grant,
		OnEvent: func(line []byte) {
			var ev protocol.Event
			if json.Unmarshal(line, &ev) == nil && ev.Ev == "out" {
				said = append(said, ev.Text)
			}
		},
	})
	term := rn.Job(driver, []string{batchPath})
	rn.Close()

	switch term.Ev {
	case "job.result":
	case "job.error":
		return nil, fmt.Errorf("svelte transform: %s", term.Message)
	case "job.killed":
		return nil, fmt.Errorf("svelte transform: killed (%s)", term.Reason)
	default:
		return nil, fmt.Errorf("svelte transform: %s", term.Internal)
	}
	if len(said) == 0 {
		return nil, fmt.Errorf("svelte transform: the host printed no result")
	}

	var out []struct {
		File     string   `json:"file"`
		Code     string   `json:"code"`
		CSS      string   `json:"css"`
		Warnings []string `json:"warnings"`
		Error    string   `json:"error"`
	}
	if err := json.Unmarshal([]byte(said[len(said)-1]), &out); err != nil {
		return nil, fmt.Errorf("svelte transform: %w", err)
	}
	res := make([]SvelteOut, len(out))
	for i, o := range out {
		res[i] = SvelteOut{File: o.File, Code: o.Code, CSS: o.CSS, Warnings: o.Warnings, Err: o.Error}
	}
	return res, nil
}
