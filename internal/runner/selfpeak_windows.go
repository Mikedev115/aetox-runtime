//go:build windows

package runner

import (
	"syscall"
	"unsafe"
)

var (
	selfKernel32 = syscall.NewLazyDLL("kernel32.dll")
	selfPsapi    = syscall.NewLazyDLL("psapi.dll")

	selfGetCurrentProcess    = selfKernel32.NewProc("GetCurrentProcess")
	selfGetProcessMemoryInfo = selfPsapi.NewProc("GetProcessMemoryInfo")
)

type selfProcessCounters struct {
	CB                         uint32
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

// selfPeakRSSMB is this process's high-water resident set in MB, read from the
// kernel's own counter. Windows keeps it per process, so the number covers the
// whole run and not the moment it is asked for — and unlike /proc, it exists
// here at all: the CLI used to report 0 MB on every Windows run.
func selfPeakRSSMB() int64 {
	h, _, _ := selfGetCurrentProcess.Call()
	var pmc selfProcessCounters
	pmc.CB = uint32(unsafe.Sizeof(pmc))
	ok, _, _ := selfGetProcessMemoryInfo.Call(h, uintptr(unsafe.Pointer(&pmc)), uintptr(pmc.CB))
	if ok == 0 {
		return 0
	}
	return int64(pmc.PeakWorkingSetSize) / (1024 * 1024)
}
