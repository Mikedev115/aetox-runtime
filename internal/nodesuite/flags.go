package nodesuite

import (
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
)

// Classification values. Everything except ClassFlagUnsupported removes a test
// from the included set that all runtimes are measured on; ClassFlagUnsupported
// is a per-runtime label recorded before the run, because a CLI gap is not a
// compatibility result and the report has to be able to say so.
const (
	ClassPlatformSkip      = "platform-skip"
	ClassRequiresInternals = "requires-internals"
	ClassFlagUnsupported   = "requires-flag-unsupported"
	ClassEnv               = "env"
)

// Spec is one runtime under measurement.
type Spec struct {
	Name     string
	Bin      string
	Prefix   []string        // fixed arguments placed before the test's own // Flags:
	Accepted map[string]bool // Node flags this runtime accepts; nil means "all"
	// NodeTestPrefix replaces Prefix when the file imports node:test. Deno's
	// own compat runner does exactly this -- `deno test` instead of `deno run`
	// when the source mentions node:test (tests/node_compat/mod.rs:514) -- and
	// Bun needs it too: `bun <file>` refuses describe()/it() with "Cannot use
	// describe outside of the test runner". A runtime with no entry here runs
	// node:test files the same way it runs everything else.
	NodeTestPrefix []string
}

// AcceptedAll reports whether the runtime takes every Node flag (the reference
// runtime does).
func (s *Spec) AcceptedAll() bool { return s.Accepted == nil }

// MissingFlag returns the first flag this runtime does not accept, or "".
func (s *Spec) MissingFlag(flags []string) string {
	if s.AcceptedAll() {
		return ""
	}
	for _, f := range flags {
		// Node splits // Flags: on whitespace alone, so a flag's value arrives
		// as its own word (--require ./test/fixtures/x.js is two words). Only
		// a word that looks like a flag can be an unsupported flag.
		if !strings.HasPrefix(f, "-") {
			continue
		}
		name := f
		if i := strings.IndexByte(name, '='); i > 0 {
			name = name[:i]
		}
		if !s.Accepted[name] {
			return name
		}
	}
	return ""
}

// Argv builds the command line exactly the way Node's runner does: the binary,
// then any fixed prefix arguments, then the test's own flags, then the test
// path last (test/testpy/__init__.py:58-96).
func (s *Spec) Argv(t *Test) []string {
	prefix := s.Prefix
	if s.NodeTestPrefix != nil && t.NodeTest {
		prefix = s.NodeTestPrefix
	}
	argv := make([]string, 0, len(prefix)+len(t.Flags)+2)
	argv = append(argv, s.Bin)
	argv = append(argv, prefix...)
	argv = append(argv, t.Flags...)
	return append(argv, t.Abs)
}

// NodeSpec is the reference runtime: every Node flag, no prefix.
func NodeSpec(bin string) Spec {
	return Spec{Name: "node", Bin: bin}
}

// AetoxSpec is aetox-rt tonight. Lane S has not landed --allow-all, so the
// grants are spelled out: the test's own checkout, a temp directory, loopback,
// every environment variable, and every child process (test/common spawns
// process.execPath for its fixtures). The grant set is recorded in the report.
func AetoxSpec(bin, suiteRoot, tmpDir string) Spec {
	return Spec{
		Name: "aetox",
		Bin:  bin,
		Prefix: []string{
			"run",
			"--allow-fs=" + suiteRoot,
			"--allow-fs=" + tmpDir,
			"--allow-net=127.0.0.1",
			"--allow-net=localhost",
			"--allow-env=*",
			"--allow-run=*",
		},
		Accepted: aetoxFlags,
	}
}

// BunSpec runs the test file directly, which is what Bun's own vendored suite
// does (test/js/node/test/parallel/CLAUDE.md: "these tests are meant to be run
// directly without the Bun test runner").
func BunSpec(bin string) Spec {
	return Spec{Name: "bun", Bin: bin, Accepted: bunFlags, NodeTestPrefix: []string{"test"}}
}

// DenoSpec runs with all permissions, the way Deno's own node_compat runner
// does (tests/node_compat/mod.rs:32 RUN_ARGS = ["run", "-A", ...]). No
// --unsafe-proto and no --quiet: both would change behaviour or hide the
// stderr the report reads.
func DenoSpec(bin string) Spec {
	return Spec{
		Name: "deno", Bin: bin,
		Prefix:         []string{"run", "-A"},
		NodeTestPrefix: []string{"test", "-A", "--no-check"},
		Accepted:       denoFlags,
	}
}

// aetoxFlags are the Node-compatible flags aetox-rt's run front door defines.
// Read from rust/src/main.rs's run_cli flag table (flags it accepts there:
// --allow-env --allow-fs --allow-native --allow-net --allow-run --cjs
// --coverage --deterministic --esm --import --max-heap --max-rss
// --print-module --require --resolve --timeout --workers). Anything else is
// rejected with "flag provided but not defined".
var aetoxFlags = setOf(
	"--require", "-r", "--import", "--max-heap", "--max-rss", "--timeout",
	"--allow-env", "--allow-fs", "--allow-net", "--allow-run", "--allow-native",
	"--cjs", "--esm", "--coverage", "--deterministic", "--workers",
)

// bunFlags are the Node flags Bun documents as accepted, plus the ones its own
// vendored suite relies on. Bun is Node-flag-compatible in the large; the
// entry that matters for the suite is --expose-gc and the --experimental-*
// family, which are deliberately absent: they are the Node-internals-adjacent
// half of the flag surface and aetox is not being held to them either.
var bunFlags = setOf(
	"--require", "-r", "--import", "--inspect", "--inspect-brk", "--inspect-wait",
	"--enable-source-maps", "--no-warnings", "--trace-warnings", "--trace-deprecation",
	"--stack-trace-limit", "--max-old-space-size", "--title", "--conditions",
	"--preserve-symlinks", "--preserve-symlinks-main", "--check", "--smol",
	"--experimental-vm-modules", "--expose-gc", "--no-deprecation",
)

// denoFlags are the Node-compatible flags Deno's `run` subcommand accepts
// directly. Deno's own compat runner does not pass Node flags through at all:
// it maps each one onto a Deno equivalent and drops the rest
// (tests/node_compat/mod.rs:522-598). Passing them through here is stricter,
// and the difference shows up as class=requires-flag-unsupported.
var denoFlags = setOf(
	"--conditions", "--inspect", "--inspect-brk", "--inspect-wait", "--check",
	"--no-check", "--watch", "--v8-flags", "--unstable-sloppy-imports",
)

func setOf(names ...string) map[string]bool {
	m := make(map[string]bool, len(names))
	for _, n := range names {
		m[n] = true
	}
	return m
}

// --- static classification -------------------------------------------------

// internalsFlag names the flag that makes a test reach Node's private
// bindings. Node only enables the internalBinding() surface with it.
var internalsFlag = "--expose-internals"

// internalsSource matches the three ways a test pulls in Node internals
// without the flag on its command line: internalBinding() from a C++ binding,
// and require('internal/...') from Node's own JS tree.
var internalsSource = regexp.MustCompile(`internalBinding\s*\(|require\s*\(\s*["'\x60]internal/`)

// ClassifyStatic decides, without running anything, what a test is.
// Returns the class and a reason; an empty class means "in the included set".
func ClassifyStatic(t Test, src []byte, st Status) (class, reason string) {
	if st.Skip {
		return ClassPlatformSkip, "parallel.status: " + st.Reason
	}
	for _, f := range t.Flags {
		if f == internalsFlag || strings.HasPrefix(f, internalsFlag+"=") {
			return ClassRequiresInternals, "// Flags: " + internalsFlag
		}
	}
	if src != nil {
		if m := internalsSource.Find(src); m != nil {
			return ClassRequiresInternals, "source uses " + string(m) + " (Node internal binding)"
		}
	}
	return "", ""
}

// Prepared is one test after the static pass.
type Prepared struct {
	Test  Test
	Class string
	Reason string
}

// Prepare reads every test file once and applies the static classification.
func Prepare(suite *Suite, tests []Test, status *statusFile) ([]Prepared, error) {
	out := make([]Prepared, 0, len(tests))
	for _, t := range tests {
		src, err := os.ReadFile(t.Abs)
		if err != nil {
			return nil, err
		}
		class, reason := ClassifyStatic(t, src, status.Lookup(t.Name))
		out = append(out, Prepared{Test: t, Class: class, Reason: reason})
	}
	return out, nil
}

// Included splits a prepared set into what every runtime is measured on and the
// rows for what was excluded, with its reason.
func Included(prep []Prepared, runtimeName string) (included []Test, excluded []Row) {
	for _, p := range prep {
		if p.Class == "" {
			included = append(included, p.Test)
			continue
		}
		excluded = append(excluded, Row{
			Runtime: runtimeName,
			Test:    p.Test.Name,
			Module:  p.Test.Module,
			Status:  StatusSkip,
			Class:   p.Class,
			Reason:  p.Reason,
		})
	}
	return included, excluded
}

// ResolveBin finds a runtime binary: an explicit path wins, then a bare name on
// PATH, then a well-known location under the tools directory.
func ResolveBin(candidate string) (string, error) {
	if candidate == "" {
		return "", os.ErrNotExist
	}
	if filepath.IsAbs(candidate) {
		if _, err := os.Stat(candidate); err != nil {
			return "", err
		}
		return candidate, nil
	}
	if p, err := exec.LookPath(candidate); err == nil {
		// The test's working directory is the Node checkout, so a relative
		// binary path would be resolved against that instead of against where
		// the runner was started. Always hand back an absolute path.
		return filepath.Abs(p)
	}
	abs, err := filepath.Abs(candidate)
	if err != nil {
		return "", err
	}
	if _, err := os.Stat(abs); err != nil {
		return "", err
	}
	return abs, nil
}
