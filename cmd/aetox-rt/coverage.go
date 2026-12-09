package main

import (
	"fmt"
	"os"
	"path/filepath"
)

// coverageEnv is how the CLI tells a host it spawns to collect V8 precise
// coverage for the jobs it runs. It is an environment variable rather than a
// protocol field on purpose: the host is a separate process started once per
// run (and once per worker), so the request belongs to that process and not to
// one job.start line; `test` reuses one host for many files and wants all of
// them in one report. The name is read by rust/src/coverage.rs.
const coverageEnv = "AETOX_COVERAGE_DIR"

// covFlag is `--coverage` with an optional directory: bare `--coverage` means
// ./coverage, `--coverage=DIR` names another one. It is a bool flag so that the
// bare spelling does not eat the next argument — `test --coverage fixtures/`
// must read fixtures/ as the directory of test files, not as the report path.
type covFlag struct {
	dir string
	set bool
}

func (c *covFlag) String() string {
	if c == nil || !c.set {
		return "false"
	}
	return c.dir
}

func (c *covFlag) Set(v string) error {
	if v == "false" {
		c.set, c.dir = false, ""
		return nil
	}
	c.set = true
	if v == "" || v == "true" {
		c.dir = "coverage"
		return nil
	}
	c.dir = v
	return nil
}

// IsBoolFlag makes the bare `-coverage` spelling mean "on" instead of
// consuming the argument after it.
func (c *covFlag) IsBoolFlag() bool { return true }

// prepare resolves the report directory, empties the report this run is about
// to write, and hands the path to every host the verb spawns. A stale
// lcov.info from an earlier run would otherwise be merged into this one and
// report lines nothing ran.
func (c *covFlag) prepare() error {
	if !c.set {
		return nil
	}
	abs, err := filepath.Abs(c.dir)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(abs, 0o755); err != nil {
		return err
	}
	report := filepath.Join(abs, "lcov.info")
	if err := os.Remove(report); err != nil && !os.IsNotExist(err) {
		return err
	}
	return os.Setenv(coverageEnv, abs)
}

// verify is the check that the promise was kept: --coverage means an lcov.info
// exists when the verb ends. A host that refused to profile (its stderr says
// why) must not leave the caller with an empty directory and a zero exit status.
func (c *covFlag) verify() error {
	if !c.set {
		return nil
	}
	abs, err := filepath.Abs(c.dir)
	if err != nil {
		return err
	}
	report := filepath.Join(abs, "lcov.info")
	st, err := os.Stat(report)
	if err != nil {
		return fmt.Errorf("--coverage: no %s was written (the host's stderr says why)", report)
	}
	if st.IsDir() {
		return fmt.Errorf("--coverage: %s is a directory", report)
	}
	fmt.Fprintf(os.Stderr, "aetox-rt: coverage written to %s\n", report)
	return nil
}
