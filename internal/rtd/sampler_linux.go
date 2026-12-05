//go:build linux

package rtd

import (
	"errors"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

// Sampler reads the host's resident set every 2 ms. That is the RSS cap here:
// cgroup v2 is not delegated to this user in WSL, so the mechanism is a
// watchdog that kills the host, never a kernel hard cap.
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
	buf := make([]byte, 512)
	path := "/proc/" + strconv.Itoa(s.pid) + "/statm"
	for {
		select {
		case <-s.stop:
			return
		case <-t.C:
			rss, err := readRSS(path, buf)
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

// readRSS returns resident bytes for one process from /proc/<pid>/statm,
// whose second field is resident pages.
func readRSS(path string, buf []byte) (int64, error) {
	f, err := openFile(path)
	if err != nil {
		return 0, err
	}
	n, err := f.Read(buf)
	_ = f.Close()
	if n <= 0 {
		if err == nil {
			err = errors.New("empty statm")
		}
		return 0, err
	}
	fields := strings.Fields(string(buf[:n]))
	if len(fields) < 2 {
		return 0, errors.New("short statm")
	}
	pages, err := strconv.ParseInt(fields[1], 10, 64)
	if err != nil {
		return 0, err
	}
	return pages * int64(pageSize), nil
}
