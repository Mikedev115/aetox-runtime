//go:build windows

package mcpserver

// The Windows half of run_node's process control: the child is placed in a Job
// Object, a kill terminates the job (every process in it, at once), closing the
// job kills whatever is left, and the resident set is read from the process
// itself — current and the peak the kernel has kept for it.

import (
	"os"
	"os/exec"
	"strconv"
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
)

// createNewProcessGroup is CREATE_NEW_PROCESS_GROUP: the child leads its own
// group, so a console event aimed at ours does not reach it.
const createNewProcessGroup = 0x00000200

// processQueryLimitedInformation is what reading another process's memory
// counters needs; it is the smallest right that works.
const processQueryLimitedInformation = 0x1000

func procAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: createNewProcessGroup}
}

// childTree is the job the node child and everything it starts live in. A Job
// Object is the only Windows handle that reaches a whole tree, including a
// detached grandchild: membership is inherited by every process the job creates
// and none of them may leave it (no JOB_OBJECT_LIMIT_BREAKAWAY_OK is set).
type childTree struct {
	job windows.Handle
	pid int
	p   *os.Process
}

// newChildTree makes an unnamed job with KILL_ON_JOB_CLOSE, so a runtime that
// dies without killing anything still takes its nodes with it. A machine that
// refuses the object leaves job zero and the fallback below.
func newChildTree() *childTree {
	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return &childTree{}
	}
	info := windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION{}
	info.BasicLimitInformation.LimitFlags = windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	if _, err := windows.SetInformationJobObject(
		job,
		windows.JobObjectExtendedLimitInformation,
		uintptr(unsafe.Pointer(&info)),
		uint32(unsafe.Sizeof(info)),
	); err != nil {
		_ = windows.CloseHandle(job)
		return &childTree{}
	}
	return &childTree{job: job}
}

// attach puts the started child into the job. It is best effort on purpose: a
// runtime that is itself inside a job on a Windows that does not nest jobs
// cannot assign one, and the call must still run and still be killable.
func (t *childTree) attach(p *os.Process) {
	t.p, t.pid = p, p.Pid
	if t.job == 0 {
		return
	}
	h, err := windows.OpenProcess(windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE, false, uint32(p.Pid))
	if err != nil {
		_ = windows.CloseHandle(t.job)
		t.job = 0
		return
	}
	defer windows.CloseHandle(h)
	if err := windows.AssignProcessToJobObject(t.job, h); err != nil {
		_ = windows.CloseHandle(t.job)
		t.job = 0
	}
}

// kill terminates the job, which terminates every process in it at once. The
// pid-based sweep is only the fallback for a machine where the job was refused.
func (t *childTree) kill() error {
	if t.job != 0 {
		return windows.TerminateJobObject(t.job, 0)
	}
	if t.p == nil {
		return nil
	}
	err := t.p.Kill()
	_ = taskkill(t.pid)
	return err
}

// release closes the job. With KILL_ON_JOB_CLOSE, this is the last sweep: a
// child the job left running (a detached server, say) does not outlive the call.
func (t *childTree) release() {
	if t.job != 0 {
		_ = windows.CloseHandle(t.job)
		t.job = 0
	}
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

// taskkill walks the tree by the pid the child still remembers: the fallback
// when there is no job to terminate.
func taskkill(pid int) error {
	cmd := exec.Command("taskkill", "/T", "/F", "/PID", strconv.Itoa(pid))
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	return cmd.Run()
}

var (
	modpsapi                 = syscall.NewLazyDLL("psapi.dll")
	procGetProcessMemoryInfo = modpsapi.NewProc("GetProcessMemoryInfo")
	modkernel32              = syscall.NewLazyDLL("kernel32.dll")
	procOpenProcess          = modkernel32.NewProc("OpenProcess")
)

// processMemoryCounters is PROCESS_MEMORY_COUNTERS, whose layout is fixed by
// the platform: the counters now and the peak the process reached while it ran.
type processMemoryCounters struct {
	Cb                         uint32
	PageFaultCount             uint32
	PeakWorkingSetSize         uintptr
	WorkingSetSize             uintptr
	QuotaPeakPagedPoolUsage    uintptr
	QuotaPagedPoolUsage        uintptr
	QuotaPeakNonPagedPoolUsage uintptr
	QuotaNonPagedPoolUsage     uintptr
	PagefileUsage              uintptr
	PeakPagefileUsage          uintptr
}

// rssSampleMB is the process's resident set now and its peak, in MB; ok is
// false when it cannot be read (already gone, or not ours to look at).
func rssSampleMB(pid int) (cur, peak int64, ok bool) {
	h, _, _ := procOpenProcess.Call(processQueryLimitedInformation, 0, uintptr(pid))
	if h == 0 {
		return 0, 0, false
	}
	defer syscall.CloseHandle(syscall.Handle(h))
	var pmc processMemoryCounters
	pmc.Cb = uint32(unsafe.Sizeof(pmc))
	r, _, _ := procGetProcessMemoryInfo.Call(h, uintptr(unsafe.Pointer(&pmc)), uintptr(pmc.Cb))
	if r == 0 {
		return 0, 0, false
	}
	const mb = 1024 * 1024
	return int64(pmc.WorkingSetSize) / mb, int64(pmc.PeakWorkingSetSize) / mb, true
}
