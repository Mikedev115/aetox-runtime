//go:build windows

package mcpserver

// The Windows half of run_node's process control: a child in its own process
// group, a kill that takes the tree with it, and the peak resident set read from
// the process itself.

import (
	"os"
	"os/exec"
	"strconv"
	"syscall"
	"unsafe"
)

// createNewProcessGroup is CREATE_NEW_PROCESS_GROUP: the child leads its own
// group, so a console event aimed at ours does not reach it and taskkill /T
// finds everything it started.
const createNewProcessGroup = 0x00000200

// processQueryLimitedInformation is what reading another process's memory
// counters needs; it is the smallest right that works.
const processQueryLimitedInformation = 0x1000

func procAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: createNewProcessGroup}
}

// killTree kills the process and, whatever happened to it, sweeps up what it
// started: taskkill /T walks the tree by the pid the child still remembers.
func killTree(p *os.Process, pid int) error {
	if p == nil {
		return nil
	}
	err := p.Kill()
	_ = taskkill(pid)
	return err
}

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
// the platform: counters and the peak the process reached while it ran.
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

// peakRSSMB is the process's peak resident set in MB, 0 when it cannot be read
// (already gone, or not ours to look at).
func peakRSSMB(pid int) int64 {
	h, _, _ := procOpenProcess.Call(processQueryLimitedInformation, 0, uintptr(pid))
	if h == 0 {
		return 0
	}
	defer syscall.CloseHandle(syscall.Handle(h))
	var pmc processMemoryCounters
	pmc.Cb = uint32(unsafe.Sizeof(pmc))
	ok, _, _ := procGetProcessMemoryInfo.Call(h, uintptr(unsafe.Pointer(&pmc)), uintptr(pmc.Cb))
	if ok == 0 {
		return 0
	}
	return int64(pmc.PeakWorkingSetSize) / (1024 * 1024)
}
