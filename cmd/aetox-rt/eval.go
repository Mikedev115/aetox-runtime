package main

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/rtd"
	"github.com/aetox/aetox-runtime/internal/runner"
)

// cmdEval is node's `-e` / `--eval` and `-p` / `--print`: code typed on the
// command line, with no script file, run through the same run path a file gets
// — same host, same grants, same flags, same event lines.
//
// The code is written to a temporary .cjs file in the job's own directory and
// that file is the entry, which is what keeps require('./x') resolving against
// the directory the person is standing in, the way node -e resolves it. A
// CommonJS file, because node's -e is CommonJS too: require works, top-level
// await does not.
func cmdEval(args []string) int {
	fs := newFlagSet("eval")
	var c common
	c.bind(fs)
	eShort := fs.String("e", "", "run this code")
	eLong := fs.String("eval", "", "run this code")
	pShort := fs.String("p", "", "run this expression and print its value")
	pLong := fs.String("print", "", "run this expression and print its value")
	watch := fs.Bool("watch", false, "re-run when a file changes")
	// `--json` keeps the event lines `-e`/`-p` have always printed; without it
	// the output is the program's own, so `-p 1+1` prints `2`.
	jsonOut := fs.Bool("json", false, "print the event lines instead of the program's own output")
	if err := fs.Parse(args); err != nil {
		failf("eval: %v", err)
		return 2
	}
	if err := c.finish(fs); err != nil {
		failf("eval: %v", err)
		return 2
	}
	// Visit, not the value, says which flags were given: -e "" and -p "" are
	// code that runs, not flags that are missing.
	given := map[string]bool{}
	fs.Visit(func(f *flag.Flag) { given[f.Name] = true })
	code, printing, err := evalCode(given, map[string]string{
		"e": *eShort, "eval": *eLong, "p": *pShort, "print": *pLong,
	})
	if err != nil {
		failf("eval: %v", err)
		return 2
	}
	if *watch {
		failf("eval: --watch needs a script: give it to run, not to -e/-p")
		return 2
	}
	cwd, err := os.Getwd()
	if err != nil {
		failf("eval: %v", err)
		return 2
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		failf("%v", err)
		return 2
	}
	nonce := evalNonce()
	path, err := writeEvalFile(cwd, evalSource(code, printing, nonce))
	if err != nil {
		failf("eval: %v", err)
		return 2
	}
	defer os.Remove(path)

	term := execEval(c, cwd, rtdPath, path, fs.Args(), !*jsonOut)
	// process.exitCode travels back as a throw the CLI recognises and keeps to
	// itself: node's own exit status, with no error line, because it is not one.
	if code, ok := evalExitCode(term, nonce); ok {
		return code
	}
	// `process.exit(n)` is node's status too, and it carries it in the terminal
	// event's message since the host stopped answering 1 for every exit.
	if code, ok := processExitStatus(term); ok {
		return code
	}
	if *jsonOut {
		printTerminal(term)
		return jobExit("eval", term)
	}
	printTerminalRaw(term)
	return jobExit("eval", term)
}

// execEval is `execJob` with the output rendered as the program's own: in raw
// mode an `out` event is its text and a newline (the exact inverse of the
// host's line splitting), an `err` event goes to stderr, and the protocol's
// other lines are not printed at all. `-p 1+1` therefore prints `2`.
//
// The one thing this cannot carry is a write with no newline in it: the host's
// line events drop the distinction between "a\nb\n" and "a\nb", so two of them
// land here as two lines. `run` does not go through this path — it is the Rust
// front door, writing bytes — and `-e`/`-p` end every write they make with a
// newline, so nothing a person types into them is affected.
func execEval(c common, cwd, rtdPath, entry string, argv []string, raw bool) runner.Terminal {
	out := func(line []byte) {
		if !raw {
			os.Stdout.Write(line)
			os.Stdout.Write([]byte("\n"))
			return
		}
		var ev struct {
			Ev   string `json:"ev"`
			Text string `json:"text"`
		}
		if json.Unmarshal(line, &ev) != nil {
			return
		}
		switch ev.Ev {
		case "out":
			os.Stdout.WriteString(ev.Text + "\n")
		case "err":
			os.Stderr.WriteString(ev.Text + "\n")
		}
	}
	rn := runner.New(runner.Options{
		RtdPath:       rtdPath,
		Cwd:           cwd,
		Timeout:       c.timeout,
		HeapMB:        c.heapMB,
		MaxRSSMB:      c.maxRSSMB,
		Deterministic: c.deterministic,
		AllowFS:       c.allowFS,
		AllowNet:      c.allowNet,
		AllowEnv:      c.allowEnv,
		AllowRun:      c.allowRun,
		AllowNative:   c.allowNative,
		Stdout:        os.Stdout,
		Stderr:        os.Stderr,
		OnEvent:       out,
	})
	term := rn.Job(entry, argv)
	rn.Close()
	return term
}

// printTerminalRaw says how a job ended when the event lines are not printed,
// in node's words: where it threw, what it said, and the kill line the runtime
// documents. A job that simply ended says nothing.
func printTerminalRaw(term runner.Terminal) {
	switch term.Ev {
	case "job.error":
		if _, ok := processExitStatus(term); ok {
			return
		}
		if term.Loc != nil && term.Loc.File != "" {
			fmt.Fprintf(os.Stderr, "%s:%d\n", term.Loc.File, term.Loc.Line)
		}
		fmt.Fprintln(os.Stderr, term.Message)
	case "job.killed":
		fmt.Fprintf(os.Stderr, "aetox-rt: killed (%s) after %d ms\n", term.Reason, term.MS)
	}
}

// processExitStatus reads `process.exit(n)` off a terminal event: the host puts
// the status in the message, because the throw that carries it is also what
// stops the program.
func processExitStatus(term runner.Terminal) (int, bool) {
	if term.Ev != "job.error" {
		return 0, false
	}
	i := strings.LastIndex(term.Message, "process.exit(")
	if i < 0 {
		return 0, false
	}
	rest := term.Message[i+len("process.exit("):]
	j := strings.Index(rest, ")")
	if j < 0 {
		return 0, false
	}
	n, err := strconv.Atoi(strings.TrimSpace(rest[:j]))
	if err != nil {
		return 0, false
	}
	return n & 0xFF, true
}

// evalCode picks the one piece of code the flags gave and says whether its
// value is printed. The four spellings are two flags, so a pair of one flag is
// a repetition and a pair of both is a question with no answer.
func evalCode(given map[string]bool, val map[string]string) (string, bool, error) {
	if given["e"] && given["eval"] {
		return "", false, fmt.Errorf("-e and --eval are one flag, give it once")
	}
	if given["p"] && given["print"] {
		return "", false, fmt.Errorf("-p and --print are one flag, give it once")
	}
	eval := given["e"] || given["eval"]
	print := given["p"] || given["print"]
	switch {
	case eval && print:
		return "", false, fmt.Errorf("-e/--eval cannot be used with -p/--print")
	case print:
		// An empty expression is undefined, as node prints it.
		if val["p"]+val["print"] == "" {
			return "void 0", true, nil
		}
		return val["p"] + val["print"], true, nil
	case eval:
		return val["e"] + val["eval"], false, nil
	}
	return "", false, fmt.Errorf("want code: -e <code> runs it, -p <expression> prints its value")
}

// evalSource is the file an eval runs.
//
// The code lands on line 1, so a throw reports the line the person typed and
// not the line a wrapper moved it to. For -p the one prefix that has to be
// there — util.inspect, from the runtime's own node:util — stays on that same
// line, and the value is printed the way node prints it: a string straight out,
// everything else through inspect, whose default depth of 2 is spelled out here
// so a later change of default cannot move it.
//
// The last line is how process.exitCode gets home. A job's result carries ok,
// not an exit status, and the CLI cannot read the job's process, so a code the
// code set is thrown as an error tagged with a per-run nonce; cmdEval matches
// that nonce, drops the line, and exits with the code. Nothing is thrown when
// the code left exitCode at 0, so an ordinary run ends the ordinary way.
func evalSource(code string, printing bool, nonce string) string {
	b := &strings.Builder{}
	if printing {
		b.WriteString(`const __aetoxUtil=require("node:util"),__aetoxValue=(`)
		b.WriteString(code)
		b.WriteString(");\n")
		b.WriteString(`process.stdout.write((typeof __aetoxValue==="string"?__aetoxValue:__aetoxUtil.inspect(__aetoxValue,{colors:false,depth:2}))+"\n");` + "\n")
	} else {
		b.WriteString(code)
		b.WriteString("\n")
	}
	b.WriteString(`if(process.exitCode)throw new Error("` + nonce + `:"+process.exitCode);` + "\n")
	return b.String()
}

// writeEvalFile puts the source where node -e's own module would stand: in the
// job's directory, and removed once the job is over. A read-only directory is
// the one case it cannot serve, and it says so rather than silently running
// from somewhere else, where every relative require would resolve wrongly.
func writeEvalFile(cwd, src string) (string, error) {
	dir, err := filepath.Abs(cwd)
	if err != nil {
		return "", err
	}
	f, err := os.CreateTemp(dir, ".aetox-eval-*.cjs")
	if err != nil {
		return "", fmt.Errorf("cannot write the eval file into %s: %w", dir, err)
	}
	name := f.Name()
	if _, err := f.WriteString(src); err != nil {
		f.Close()
		os.Remove(name)
		return "", err
	}
	if err := f.Close(); err != nil {
		os.Remove(name)
		return "", err
	}
	return name, nil
}

// evalNonce makes the exit-code marker unguessable, so a program that throws
// an error of its own can never be read as one.
func evalNonce() string {
	var b [8]byte
	if _, err := rand.Read(b[:]); err != nil {
		return strconv.FormatInt(time.Now().UnixNano(), 16)
	}
	return hex.EncodeToString(b[:])
}

// evalExitCode reads the status the eval's last line threw back. The status is
// masked to a byte the way node masks it, so `process.exitCode=256` is 0 and
// `-1` is 255; anything that is not that throw is the program's own end.
func evalExitCode(term runner.Terminal, nonce string) (int, bool) {
	if term.Ev != "job.error" {
		return 0, false
	}
	i := strings.LastIndex(term.Message, nonce+":")
	if i < 0 {
		return 0, false
	}
	code, err := strconv.Atoi(strings.TrimSpace(term.Message[i+len(nonce)+1:]))
	if err != nil {
		return 0, false
	}
	return code & 0xFF, true
}
