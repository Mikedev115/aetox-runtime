//go:build !linux && !windows

package rtd

// Sampler is the non-Linux stub: this runtime is built and run on WSL, so RSS
// sampling from /proc only exists there. It still compiles elsewhere so the
// tree is buildable on Windows, where it reports no peak and never trips.
type Sampler struct {
	cap  int64
	trip chan int64
}

// NewSampler returns a stub sampler.
func NewSampler(pid int, cap int64) *Sampler {
	return &Sampler{cap: cap, trip: make(chan int64, 1)}
}

// Start is a no-op here.
func (s *Sampler) Start() {}

// Stop is a no-op here.
func (s *Sampler) Stop() {}

// Arm is a no-op here.
func (s *Sampler) Arm() {}

// Disarm is a no-op here.
func (s *Sampler) Disarm() {}

// Tripped is always false here.
func (s *Sampler) Tripped() bool { return false }

// Peak is always 0 here.
func (s *Sampler) Peak() int64 { return 0 }

// Trip never delivers here.
func (s *Sampler) Trip() <-chan int64 { return s.trip }
