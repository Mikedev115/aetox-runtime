//go:build windows

package main

import (
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

// watch samples the RSS of the process tree under root every `every` until
// done closes, and returns the largest total it saw. The first sample is taken
// before the first tick: a warm bun run is over in under 20 ms, and a sampler
// that waits for its tick records nothing.
func watch(root int, every time.Duration, done <-chan struct{}) int64 {
	tick := time.NewTicker(every)
	defer tick.Stop()
	peak := treeRSS(uint32(root))
	last := peak
	for {
		select {
		case <-done:
			if last > peak {
				peak = last
			}
			return peak
		case <-tick.C:
			last = treeRSS(uint32(root))
			if last > peak {
				peak = last
			}
		}
	}
}

var (
	psapi                    = windows.NewLazySystemDLL("psapi.dll")
	procGetProcessMemoryInfo = psapi.NewProc("GetProcessMemoryInfo")
)

// processMemoryCounters is PROCESS_MEMORY_COUNTERS from psapi.h.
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

func procRSS(pid uint32) int64 {
	h, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
	if err != nil {
		return 0
	}
	defer windows.CloseHandle(h)
	var c processMemoryCounters
	c.Cb = uint32(unsafe.Sizeof(c))
	r, _, _ := procGetProcessMemoryInfo.Call(uintptr(h), uintptr(unsafe.Pointer(&c)), uintptr(c.Cb))
	if r == 0 {
		return 0
	}
	return int64(c.WorkingSetSize)
}

// treeRSS sums the working set of root and its descendants. One Toolhelp
// snapshot a sample builds the parent map — that walks process entries and
// opens no handles, which matters on a machine with hundreds of processes —
// and a handle is opened only for the handful that belong to the tree. Opening
// one for every process on every tick made the sampler itself the load, and a
// corpus that reads 2.6 s unsampled read 9.9 s under it.
func treeRSS(root uint32) int64 {
	snap, err := windows.CreateToolhelp32Snapshot(windows.TH32CS_SNAPPROCESS, 0)
	if err != nil {
		return 0
	}
	defer windows.CloseHandle(snap)
	children := make(map[uint32][]uint32, 256)
	var pe windows.ProcessEntry32
	pe.Size = uint32(unsafe.Sizeof(pe))
	if err := windows.Process32First(snap, &pe); err != nil {
		return 0
	}
	for {
		children[pe.ParentProcessID] = append(children[pe.ParentProcessID], pe.ProcessID)
		if err := windows.Process32Next(snap, &pe); err != nil {
			break
		}
	}
	var total int64
	queue := []uint32{root}
	seen := make(map[uint32]bool, 16)
	for len(queue) > 0 {
		p := queue[0]
		queue = queue[1:]
		if seen[p] {
			continue
		}
		seen[p] = true
		total += procRSS(p)
		queue = append(queue, children[p]...)
	}
	return total
}
