//go:build !windows

package pkg

// A deadline that ends a script has to end everything the script started, and
// nothing else. On Unix the script leads a process group of its own and the
// kill addresses that group; the caller's own group is never signalled, because
// the same kill that stops a runaway postinstall would otherwise stop the
// installer — on Linux, SIGKILL to -pid of the shared group is exit 9 and no
// report at all.

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"
)

// needSleep skips a test where there is no sleep to overrun a deadline with.
func needSleep(t *testing.T) {
	t.Helper()
	if _, err := exec.LookPath("sleep"); err != nil {
		t.Skip("sleep is not on PATH")
	}
}

// callerCanary starts a child in the caller's own process group and reports
// when it ends. A deadline kill that addresses the caller's group ends this
// child too, so one still running afterwards is the proof the group was left
// alone.
func callerCanary(t *testing.T, seconds string) <-chan error {
	t.Helper()
	cmd := exec.Command("sleep", seconds)
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- cmd.Wait() }()
	t.Cleanup(func() {
		_ = cmd.Process.Kill()
		select {
		case <-done:
		case <-time.After(5 * time.Second):
		}
	})
	return done
}

// sleepersFor is the pids of the processes running sleep for that many seconds,
// read from the kernel's own table: what a killed script leaves behind is
// invisible from anywhere else once its parent has ended.
func sleepersFor(seconds string) []int {
	entries, err := os.ReadDir("/proc")
	if err != nil {
		return nil
	}
	var pids []int
	for _, e := range entries {
		pid, err := strconv.Atoi(e.Name())
		if err != nil {
			continue
		}
		b, err := os.ReadFile(filepath.Join("/proc", e.Name(), "cmdline"))
		if err != nil {
			continue
		}
		args := strings.Split(strings.TrimRight(string(b), "\x00"), "\x00")
		if len(args) == 2 && filepath.Base(args[0]) == "sleep" && args[1] == seconds {
			pids = append(pids, pid)
		}
	}
	return pids
}

func TestAScriptRunsInAProcessGroupOfItsOwn(t *testing.T) {
	needSleep(t)
	cmd := exec.Command("sleep", "30")
	ownProcessGroup(cmd)
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = cmd.Process.Kill(); _ = cmd.Wait() })
	group, err := syscall.Getpgid(cmd.Process.Pid)
	if err != nil {
		t.Fatalf("the script has no process group: %v", err)
	}
	if group != cmd.Process.Pid {
		t.Fatalf("the script is in group %d, want the group it leads, %d", group, cmd.Process.Pid)
	}
	caller, err := syscall.Getpgid(os.Getpid())
	if err != nil {
		t.Fatal(err)
	}
	if group == caller {
		t.Fatalf("the script shares the caller's group %d, which the deadline would then address", caller)
	}
}

func TestEndingAScriptWithoutItsOwnGroupLeavesTheCallerAlone(t *testing.T) {
	needSleep(t)
	caller, err := syscall.Getpgid(os.Getpid())
	if err != nil {
		t.Fatal(err)
	}
	canary := callerCanary(t, "1400")
	// No ownProcessGroup: this script is born into the caller's group, which is
	// the case the deadline must not answer with a group kill.
	cmd := exec.Command("sleep", "30")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	killTree(scriptTarget(cmd))
	_ = cmd.Wait()

	select {
	case err := <-canary:
		t.Fatalf("the kill reached the caller's own group: its child ended (%v)", err)
	case <-time.After(200 * time.Millisecond):
	}
	if group, err := syscall.Getpgid(os.Getpid()); err != nil || group != caller {
		t.Fatalf("the caller's group is %d (err %v), want %d", group, err, caller)
	}
}

// awaitSleepers waits until that many sleeps are running, so a kill has
// something to miss: the shell has forked them by then and the test is not
// passing because nothing was there.
func awaitSleepers(t *testing.T, seconds string, want int, within time.Duration) {
	t.Helper()
	deadline := time.Now().Add(within)
	for {
		if got := sleepersFor(seconds); len(got) >= want {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("only %d of %d sleeps are running", len(sleepersFor(seconds)), want)
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func TestKillingTheGroupEndsWhatTheScriptStarted(t *testing.T) {
	needSleep(t)
	// No sandbox in the way here: this is killTree against a shell that started
	// work of its own, which is the case an unconfined Linux host is left with.
	cmd := exec.Command("/bin/sh", "-c", "sleep 1360 & sleep 1360")
	ownProcessGroup(cmd)
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS == "linux" {
		awaitSleepers(t, "1360", 2, 5*time.Second)
	}
	killTree(scriptTarget(cmd))
	_ = cmd.Wait()
	if runtime.GOOS != "linux" {
		return
	}
	deadline := time.Now().Add(10 * time.Second)
	for {
		left := sleepersFor("1360")
		if len(left) == 0 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("what the script started outlived the kill: %v", left)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func TestAScriptsDeadlineEndsItsOwnGroupAndNotTheCaller(t *testing.T) {
	needSleep(t)
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"app"}`)
	// A shell waiting on a sleep, and a second sleeper left behind it: the
	// deadline has to end both. The number is what marks the two as this
	// script's own, so they can be counted from outside.
	p := installed(t, root, "slow", "1.0.0",
		map[string]string{"install": "sleep 1370 & sleep 1370"}, "")
	lf := &Lockfile{Name: "app", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                  {Name: "app"},
		"node_modules/slow": p,
	}}
	canary := callerCanary(t, "1400")

	start := time.Now()
	rep, err := RunScripts(lf, ScriptOptions{Root: root, Timeout: 500 * time.Millisecond, Allow: []string{"slow"}})
	took := time.Since(start)
	if err == nil {
		t.Fatalf("a script that never ends was reported as done: %+v", rep.Ran)
	}
	if took > 10*time.Second {
		t.Fatalf("the deadline did not end the script; it took %s", took)
	}
	if len(rep.Ran) != 1 || rep.Ran[0].OK {
		t.Errorf("runs are %+v", rep.Ran)
	}

	// The caller and the child it started in its own group are both still here.
	select {
	case err := <-canary:
		t.Fatalf("the deadline ended the caller's own child: %v", err)
	case <-time.After(200 * time.Millisecond):
	}

	if runtime.GOOS != "linux" {
		return // no /proc, so nothing here can count what the script left behind
	}
	if left := sleepersFor("1400"); len(left) == 0 {
		t.Fatalf("the test cannot see a running sleep, so finding none below would prove nothing")
	}
	deadline := time.Now().Add(10 * time.Second)
	for {
		left := sleepersFor("1370")
		if len(left) == 0 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("what the script started outlived the deadline: %v", left)
		}
		time.Sleep(50 * time.Millisecond)
	}
}
