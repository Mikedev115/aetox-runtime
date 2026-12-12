//go:build windows

package browser

import (
	"syscall"
	"unsafe"
)

var (
	memKernel32 = syscall.NewLazyDLL("kernel32.dll")
	memPsapi    = syscall.NewLazyDLL("psapi.dll")

	memOpenProcess          = memKernel32.NewProc("OpenProcess")
	memCloseHandle          = memKernel32.NewProc("CloseHandle")
	memGetProcessMemoryInfo = memPsapi.NewProc("GetProcessMemoryInfo")
)

type memProcessCounters struct {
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

// pidWorkingSetMB is one process's resident bytes in MB, or 0 when the handle
// cannot be read (a process that exited between the browser listing it and
// this call is the ordinary case).
func pidWorkingSetMB(pid int) int64 {
	h, _, _ := memOpenProcess.Call(0x1000, 0, uintptr(pid))
	if h == 0 {
		return 0
	}
	defer memCloseHandle.Call(h)
	var pmc memProcessCounters
	pmc.CB = uint32(unsafe.Sizeof(pmc))
	ok, _, _ := memGetProcessMemoryInfo.Call(h, uintptr(unsafe.Pointer(&pmc)), uintptr(pmc.CB))
	if ok == 0 {
		return 0
	}
	return int64(pmc.WorkingSetSize) / (1024 * 1024)
}
