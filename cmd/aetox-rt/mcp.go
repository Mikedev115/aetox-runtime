package main

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/aetox/aetox-runtime/internal/mcpserver"
	"github.com/aetox/aetox-runtime/internal/rtd"
)

// cmdMCP serves run_js to an MCP client over stdio (docs/A1-TOOL-CONTRACT.md):
// newline-delimited JSON-RPC 2.0 on stdin/stdout, human lines on stderr.
//
// One aetox-rtd host per session, spawned by the first tool call. The grants
// named here are the session's floor: a call may add its own, never take one
// away.
func cmdMCP(args []string) int {
	fs := newFlagSet("mcp")
	cwd := fs.String("cwd", "", "project root tool calls resolve against (default: the directory aetox-rt was started in)")
	auditPath := fs.String("audit", "", "write job records and grant decisions to this JSONL file")
	var allowFS, allowNet, allowEnv stringList
	fs.Var(&allowFS, "allow-fs", "grant fs access to PATH for the session (repeatable)")
	fs.Var(&allowNet, "allow-net", "grant net access to HOST[:PORT] for the session (repeatable)")
	fs.Var(&allowEnv, "allow-env", "grant reading env NAME for the session (repeatable)")
	if err := fs.Parse(args); err != nil {
		failf("mcp: %v", err)
		return 2
	}
	if fs.NArg() > 0 {
		failf("mcp: unexpected argument %q", fs.Arg(0))
		return 2
	}

	wd, err := os.Getwd()
	if err != nil {
		failf("mcp: %v", err)
		return 2
	}
	if *cwd != "" {
		abs, err := filepath.Abs(*cwd)
		if err != nil {
			failf("mcp: --cwd=%s: %v", *cwd, err)
			return 2
		}
		if st, err := os.Stat(abs); err != nil || !st.IsDir() {
			failf("mcp: --cwd=%s is not a directory", *cwd)
			return 2
		}
		wd = abs
	}
	auditAbs := *auditPath
	if auditAbs != "" {
		if abs, err := filepath.Abs(auditAbs); err == nil {
			auditAbs = abs
		}
	}

	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("mcp: %v", err)
		return 2
	}
	fmt.Fprintf(os.Stderr, "aetox-rt: %s; project root %s\n", mcpserver.Describe(), wd)
	srv := mcpserver.New(mcpserver.Options{
		RtdPath:  rtdPath,
		Cwd:      wd,
		Audit:    auditAbs,
		AllowFS:  allowFS,
		AllowNet: allowNet,
		AllowEnv: allowEnv,
		Log:      os.Stderr,
	})
	if err := srv.Serve(os.Stdin, os.Stdout); err != nil {
		failf("mcp: %v", err)
		return 2
	}
	return 0
}

