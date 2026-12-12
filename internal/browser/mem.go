package browser

import (
	"encoding/json"
	"os"
	"sync"
	"sync/atomic"
	"time"
)

// The memory probe exists for one question: where a run's resident set goes.
// AETOX_MEM names a file, and every page appends one JSON line per sample there
// — the page's own heap and DOM counters, and the browser's process list with
// each process's working set. It is off unless the environment names a file,
// and it never changes what a run does.
var (
	memOnce sync.Once
	memPath string
	memKnown bool

	memMu  sync.Mutex
	memSeq atomic.Int64
)

func memOn() bool {
	memOnce.Do(func() {
		memPath = os.Getenv("AETOX_MEM")
		memKnown = memPath != ""
	})
	return memKnown
}

type memProcess struct {
	Type string  `json:"type"`
	ID   int     `json:"id"`
	CPU  float64 `json:"cpu,omitempty"`
	RSS  int64   `json:"rss_mb,omitempty"`
}

type memSample struct {
	N         int64        `json:"n"`
	At        int64        `json:"at_ms"`
	Page      string       `json:"page"`
	Tag       string       `json:"tag"`
	Label     string       `json:"label,omitempty"`
	HeapUsed  float64      `json:"heap_used_mb,omitempty"`
	HeapTotal float64      `json:"heap_total_mb,omitempty"`
	Docs      int          `json:"documents,omitempty"`
	Nodes     int          `json:"nodes,omitempty"`
	Listeners int          `json:"listeners,omitempty"`
	Procs     []memProcess `json:"procs,omitempty"`
	Err       string       `json:"err,omitempty"`
}

// Probe appends one sample of this page's memory to the probe file. tag says
// which side of a navigation the sample was taken on.
func (p *Page) Probe(tag string) {
	if !memOn() || p == nil || p.b == nil {
		return
	}
	s := memSample{N: memSeq.Add(1), At: time.Now().UnixMilli(), Page: p.base, Tag: tag}
	p.mu.Lock()
	s.Label = p.label
	p.mu.Unlock()

	var heap struct {
		UsedSize  float64 `json:"usedSize"`
		TotalSize float64 `json:"totalSize"`
	}
	if err := p.b.Call(p.sess, "Runtime.getHeapUsage", nil, &heap); err == nil {
		s.HeapUsed = float64(int64(heap.UsedSize/1024/1024*10)) / 10
		s.HeapTotal = float64(int64(heap.TotalSize/1024/1024*10)) / 10
	} else {
		s.Err = err.Error()
	}
	var dom struct {
		Documents       int `json:"documents"`
		Nodes           int `json:"nodes"`
		JSEventListeners int `json:"jsEventListeners"`
	}
	if err := p.b.Call(p.sess, "Memory.getDOMCounters", nil, &dom); err == nil {
		s.Docs, s.Nodes, s.Listeners = dom.Documents, dom.Nodes, dom.JSEventListeners
	}
	var info struct {
		ProcessInfo []struct {
			Type    string  `json:"type"`
			ID      int     `json:"id"`
			CPUTime float64 `json:"cpuTime"`
		} `json:"processInfo"`
	}
	if err := p.b.Call("", "SystemInfo.getProcessInfo", nil, &info); err == nil {
		for _, pi := range info.ProcessInfo {
			s.Procs = append(s.Procs, memProcess{Type: pi.Type, ID: pi.ID, CPU: pi.CPUTime, RSS: pidWorkingSetMB(pi.ID)})
		}
	}
	line, err := json.Marshal(s)
	if err != nil {
		return
	}
	line = append(line, '\n')
	memMu.Lock()
	f, err := os.OpenFile(memPath, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
	if err == nil {
		_, _ = f.Write(line)
		_ = f.Close()
	}
	memMu.Unlock()
}
