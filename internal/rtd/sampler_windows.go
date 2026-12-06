//go:build windows

package rtd

import (
	"sync"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"
)

// Sampler reads the host's resident set every 2 ms from the Windows process
// counters. The mechanism is the same watchdog as on Linux: the CLI kills the
// host when the cap is crossed, never a kernel hard cap.
type Sampler struct {
	pid  int
	cap  int64 // bytes; 0 disables enforcement
	tick time.Duration

	peak    int64 // bytes, monotonic
	armed   atomic.Bool
	tripped atomic.Bool
	trip    chan int64

	stop     chan struct{}
	done     chan struct{}
	stopOnce sync.Once
}

var (
	modkernel32 = syscall.NewLazyDLL("kernel32.dll")
	modpsapi    = syscall.NewLazyDLL("psapi.dll")

	procOpenProcess          = modkernel32.NewProc("OpenProcess")
	procCloseHandle          = modkernel32.NewProc("CloseHandle")
	procGetProcessMemoryInfo = modpsapi.NewProc("GetProcessMemoryInfo")
)

// PROCESS_QUERY_LIMITED_INFORMATION is enough for GetProcessMemoryInfo on
// Vista and later, and it is the least privilege that answers the question.
const processQueryLimitedInformation = 0x1000

type processMemoryCounters struct {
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

// NewSampler watches pid; cap is in bytes and 0 means observe only.
func NewSampler(pid int, cap int64) *Sampler {
	return &Sampler{
		pid:  pid,
		cap:  cap,
		tick: 2 * time.Millisecond,
		trip: make(chan int64, 1),
		stop: make(chan struct{}),
		done: make(chan struct{}),
	}
}

// Start begins sampling.
func (s *Sampler) Start() { go s.loop() }

// Stop ends sampling and waits for the goroutine.
func (s *Sampler) Stop() {
	s.stopOnce.Do(func() { close(s.stop) })
	<-s.done
}

// Arm starts enforcing the cap for the job that is about to run; a stale
// overrun from the previous job is cleared first.
func (s *Sampler) Arm() {
	s.tripped.Store(false)
	select {
	case <-s.trip:
	default:
	}
	s.armed.Store(true)
}

// Disarm stops enforcing between jobs.
func (s *Sampler) Disarm() { s.armed.Store(false) }

// Tripped reports whether the cap was crossed since the last Arm.
func (s *Sampler) Tripped() bool { return s.tripped.Load() }

// Peak returns the highest RSS seen, in bytes.
func (s *Sampler) Peak() int64 { return atomic.LoadInt64(&s.peak) }

// Trip delivers the RSS that crossed the cap.
func (s *Sampler) Trip() <-chan int64 { return s.trip }

func (s *Sampler) loop() {
	defer close(s.done)
	t := time.NewTicker(s.tick)
	defer t.Stop()
	for {
		select {
		case <-s.stop:
			return
		case <-t.C:
			rss, err := workingSet(s.pid)
			if err != nil {
				continue
			}
			for {
				old := atomic.LoadInt64(&s.peak)
				if rss <= old || atomic.CompareAndSwapInt64(&s.peak, old, rss) {
					break
				}
			}
			if s.cap > 0 && rss > s.cap && s.armed.Load() && !s.tripped.Swap(true) {
				select {
				case s.trip <- rss:
				default:
				}
			}
		}
	}
}

// workingSet returns the resident bytes of one process.
func workingSet(pid int) (int64, error) {
	h, _, err := procOpenProcess.Call(processQueryLimitedInformation, 0, uintptr(pid))
	if h == 0 {
		return 0, err
	}
	defer procCloseHandle.Call(h)
	var pmc processMemoryCounters
	pmc.CB = uint32(unsafe.Sizeof(pmc))
	ok, _, err := procGetProcessMemoryInfo.Call(h, uintptr(unsafe.Pointer(&pmc)), uintptr(pmc.CB))
	if ok == 0 {
		return 0, err
	}
	return int64(pmc.WorkingSetSize), nil
}
