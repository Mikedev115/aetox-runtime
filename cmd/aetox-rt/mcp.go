package main

import (
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/aetox/aetox-runtime/internal/mcpserver"
	"github.com/aetox/aetox-runtime/internal/mcpsupervisor"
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
	config := fs.String("config", "", "supervisor config; default ./aetox-mcp.json when the file exists")
	// `stateful` is sent as a field of every job.start, so the host never has to
	// guess from its environment what this session asked for. It is on for `mcp`
	// and off everywhere else: a session runs the same file many times and pays
	// V8's startup once, a one-job command wants its memory back.
	stateful := fs.Bool("stateful", true, "keep one realm (isolate, context, module table) across the session's jobs; --stateful=false builds a new isolate per call")
	clean := fs.Bool("clean", false, "the opposite of --stateful: a new isolate for every call (same as --stateful=false)")
	if err := fs.Parse(args); err != nil {
		failf("mcp: %v", err)
		return 2
	}
	if fs.NArg() > 0 {
		failf("mcp: unexpected argument %q", fs.Arg(0))
		return 2
	}
	keepRealm := *stateful
	statefulSet := false
	fs.Visit(func(f *flag.Flag) {
		if f.Name == "stateful" {
			statefulSet = true
		}
	})
	if *clean && statefulSet && *stateful {
		failf("mcp: --clean and --stateful=true ask for opposite things")
		return 2
	}
	if !statefulSet && *clean {
		keepRealm = false
	}
	// A front door may set the session's default itself (`aetox-rt mcp
	// --no-stateful` sets AETOX_STATEFUL=0 before the tools binary starts), and
	// a shell may set it for every session. A flag the person typed outranks
	// both; with neither, an mcp session keeps its realm.
	if !statefulSet && !*clean {
		if v, ok := os.LookupEnv("AETOX_STATEFUL"); ok {
			keepRealm = statefulFromEnv(v)
		}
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
	cfgPath := *config
	if cfgPath == "" {
		if st, err := os.Stat("aetox-mcp.json"); err == nil && !st.IsDir() {
			cfgPath = "aetox-mcp.json"
		}
	}
	auditAbs := *auditPath
	if auditAbs != "" {
		if abs, err := filepath.Abs(auditAbs); err == nil {
			auditAbs = abs
		}
	}

	if cfgPath != "" {
		return runMCPSupervisor(cfgPath, auditAbs)
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("mcp: %v", err)
		return 2
	}
	realm := "a new isolate per call (--clean)"
	if keepRealm {
		realm = "one realm kept for the session"
	}
	fmt.Fprintf(os.Stderr, "aetox-rt: %s; project root %s; %s\n", mcpserver.Describe(), wd, realm)
	srv := mcpserver.New(mcpserver.Options{
		RtdPath:  rtdPath,
		Cwd:      wd,
		Audit:    auditAbs,
		AllowFS:  allowFS,
		AllowNet: allowNet,
		AllowEnv: allowEnv,
		Stateful: &keepRealm,
		Log:      os.Stderr,
	})
	if err := srv.Serve(os.Stdin, os.Stdout); err != nil {
		failf("mcp: %v", err)
		return 2
	}
	return 0
}

// statefulFromEnv reads AETOX_STATEFUL the way the host reads it, so a session
// started with `--no-stateful` at the front door and one started with
// `--stateful=false` here end in the same place.
func statefulFromEnv(v string) bool {
	switch strings.ToLower(strings.TrimSpace(v)) {
	case "0", "false", "off", "no":
		return false
	}
	return true
}

// runMCPSupervisor serves the servers aetox-mcp.json lists under one budget:
// each in its own process group, each sampled for RSS, each restarted within
// its policy, all behind one namespaced tools/list.
func runMCPSupervisor(cfgPath, auditAbs string) int {
	cfg, err := mcpsupervisor.Load(cfgPath)
	if err != nil {
		failf("mcp: %v", err)
		return 2
	}
	fmt.Fprintf(os.Stderr, "aetox-rt: mcp supervisor: %d server(s) from %s\n", len(cfg.Servers), cfgPath)
	sup := mcpsupervisor.New(cfg, auditAbs, os.Stderr)
	if err := sup.Run(os.Stdin, os.Stdout); err != nil {
		failf("mcp: %v", err)
		return 2
	}
	return 0
}
