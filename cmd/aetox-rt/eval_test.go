package main

import (
	"strings"
	"testing"

	"github.com/aetox/aetox-runtime/internal/runner"
)

// TestEvalCode pins which spelling reaches which mode: the four spellings are
// two flags, an empty -p is undefined rather than missing code, and the pair
// that asks for two things at once is refused.
func TestEvalCode(t *testing.T) {
	tests := []struct {
		name     string
		given    map[string]bool
		val      map[string]string
		code     string
		printing bool
		wantErr  bool
	}{
		{"-e runs", map[string]bool{"e": true}, map[string]string{"e": "console.log(1)"}, "console.log(1)", false, false},
		{"--eval runs", map[string]bool{"eval": true}, map[string]string{"eval": "1+1"}, "1+1", false, false},
		{"-p prints", map[string]bool{"p": true}, map[string]string{"p": "1+2"}, "1+2", true, false},
		{"--print prints", map[string]bool{"print": true}, map[string]string{"print": "({a:1})"}, "({a:1})", true, false},
		{"empty -p is undefined", map[string]bool{"p": true}, map[string]string{}, "void 0", true, false},
		{"-e empty runs nothing", map[string]bool{"e": true}, map[string]string{}, "", false, false},
		{"both modes refused", map[string]bool{"e": true, "p": true}, map[string]string{"e": "1", "p": "2"}, "", false, true},
		{"one flag twice refused", map[string]bool{"e": true, "eval": true}, map[string]string{"e": "1", "eval": "2"}, "", false, true},
		{"nothing refused", map[string]bool{}, map[string]string{}, "", false, true},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			code, printing, err := evalCode(tc.given, tc.val)
			if (err != nil) != tc.wantErr {
				t.Fatalf("err = %v, want error %v", err, tc.wantErr)
			}
			if tc.wantErr {
				return
			}
			if code != tc.code || printing != tc.printing {
				t.Fatalf("got (%q, %v), want (%q, %v)", code, printing, tc.code, tc.printing)
			}
		})
	}
}

// TestEvalSourceKeepsTheCodeOnLineOne is what makes an error report the line
// the person typed: the wrapper may add lines after the code, never before it.
func TestEvalSourceKeepsTheCodeOnLineOne(t *testing.T) {
	plain := evalSource("console.log(1)", false, "n0nce")
	if !strings.HasPrefix(plain, "console.log(1)\n") {
		t.Fatalf("-e source does not start with the code:\n%s", plain)
	}
	if strings.Contains(plain, "node:util") {
		t.Fatalf("-e source carries the print wrapper:\n%s", plain)
	}
	printed := evalSource("({a:1})", true, "n0nce")
	lines := strings.Split(printed, "\n")
	if !strings.HasPrefix(lines[0], `const __aetoxUtil=require("node:util"),__aetoxValue=(({a:1}));`) {
		t.Fatalf("-p source does not evaluate the expression on line 1:\n%s", printed)
	}
	if !strings.Contains(lines[1], "node:util") && !strings.Contains(lines[1], "__aetoxUtil.inspect") {
		t.Fatalf("-p source does not print through util.inspect:\n%s", printed)
	}
	for _, src := range []string{plain, printed} {
		tail := src[strings.LastIndex(src, "\n"+`if(process.exitCode)`):]
		if !strings.Contains(tail, `"n0nce:`) {
			t.Fatalf("source does not carry the exit-code nonce:\n%s", src)
		}
	}
}

// TestEvalExitCode pins the one terminal event the CLI keeps to itself: the
// thrown status, and nothing else — an ordinary error is still an error.
func TestEvalExitCode(t *testing.T) {
	tests := []struct {
		name string
		term runner.Terminal
		code int
		ok   bool
	}{
		{"thrown status", runner.Terminal{Ev: "job.error", Message: "Error: n0nce:3"}, 3, true},
		{"masked like node", runner.Terminal{Ev: "job.error", Message: "Error: n0nce:-1"}, 255, true},
		{"a normal error", runner.Terminal{Ev: "job.error", Message: "Error: boom"}, 0, false},
		{"a success", runner.Terminal{Ev: "job.result", OK: true}, 0, false},
		{"a kill", runner.Terminal{Ev: "job.killed", Reason: "timeout"}, 0, false},
		{"not a number", runner.Terminal{Ev: "job.error", Message: "Error: n0nce:x"}, 0, false},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			code, ok := evalExitCode(tc.term, "n0nce")
			if code != tc.code || ok != tc.ok {
				t.Fatalf("got (%d, %v), want (%d, %v)", code, ok, tc.code, tc.ok)
			}
		})
	}
}

// TestHasEvalFlag pins the dispatch: an eval starts with a flag, and a verb is
// never read as one.
func TestHasEvalFlag(t *testing.T) {
	tests := []struct {
		args []string
		want bool
	}{
		{[]string{"-e", "console.log(1)"}, true},
		{[]string{"--eval", "1"}, true},
		{[]string{"-p", "1+2"}, true},
		{[]string{"--print=1+2"}, true},
		{[]string{"-e=1"}, true},
		{[]string{"--allow-env=HOME", "-p", "process.env.HOME"}, true},
		{[]string{"--deterministic", "-p", "Date.now()"}, true},
		{[]string{"run", "-e", "x"}, false},
		{[]string{"--verbose"}, false},
		{[]string{"-x"}, false},
		{[]string{"--", "-e"}, false},
	}
	for _, tc := range tests {
		if got := hasEvalFlag(tc.args); got != tc.want {
			t.Errorf("hasEvalFlag(%q) = %v, want %v", tc.args, got, tc.want)
		}
	}
}
