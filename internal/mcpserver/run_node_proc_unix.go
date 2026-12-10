//go:build !windows

package mcpserver

// The Unix half of run_node's process control: the child leads its own process
// group, a kill takes the whole group, and the resident set is read from the
// kernel's own counters for the process.

import (
	"bufio"
	"os"
	"strconv"
	"strings"
	"syscall"
)

func procAttr() *syscall.SysProcAttr {
	// The child becomes the leader of a new group, so its own children inherit
	// the group id and one kill reaches all of them.
	return &syscall.SysProcAttr{Setpgid: true}
}

// childTree is the process group the node child leads. Its pid is the group id,
// so a job that forks still dies whole.
type childTree struct {
	pid int
	p   *os.Process
}

func newChildTree() *childTree { return &childTree{} }

// attach records the child the group is named after.
func (t *childTree) attach(p *os.Process) { t.p, t.pid = p, p.Pid }

// kill signals the group with SIGKILL, which no member can catch or ignore.
func (t *childTree) kill() error {
	if t.pid > 0 {
		if err := syscall.Kill(-t.pid, syscall.SIGKILL); err == nil {
			return nil
		}
	}
	if t.p != nil {
		return t.p.Kill()
	}
	return nil
}

// release has nothing to sweep: the group is already gone, and a Unix process
// that leaves its group (setsid) is out of reach of both.
func (t *childTree) release() {}

// rssSampleMB is the process's resident set now and its high-water mark, in MB;
// ok is false when it cannot be read. VmHWM is the kernel's own peak, so the
// figure is the whole history even when the process has already gone.
func rssSampleMB(pid int) (cur, peak int64, ok bool) {
	f, err := os.Open("/proc/" + strconv.Itoa(pid) + "/status")
	if err != nil {
		return 0, 0, false
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	var haveRSS, havePeak bool
	for s.Scan() {
		line := s.Text()
		switch {
		case strings.HasPrefix(line, "VmHWM:"):
			if v, ok := kbField(line); ok {
				peak, havePeak = v, true
			}
		case strings.HasPrefix(line, "VmRSS:"):
			if v, ok := kbField(line); ok {
				cur, haveRSS = v, true
			}
		}
		if haveRSS && havePeak {
			break
		}
	}
	if !haveRSS && !havePeak {
		return 0, 0, false
	}
	return cur, peak, true
}

// peakRSSMB is one process's peak resident set in MB, 0 when it cannot be read.
// The sampler above takes the current figure as well; this is the single number
// a caller that only wants the peak asks for.
func peakRSSMB(pid int) int64 {
	if _, peak, ok := rssSampleMB(pid); ok {
		return peak
	}
	return 0
}

// kbField reads the kB figure of one /proc/<pid>/status line, in MB.
func kbField(line string) (int64, bool) {
	fields := strings.Fields(line)
	if len(fields) < 2 {
		return 0, false
	}
	kb, err := strconv.ParseInt(fields[1], 10, 64)
	if err != nil {
		return 0, false
	}
	return kb / 1024, true
}
