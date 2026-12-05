// Command fakehost stands in for aetox-rtd while the real host is being
// built. It speaks protocol v0 and fakes the four endings aetox-rt needs to be
// tested against: pass, error, a job that never finishes, and a job that eats
// memory. It lives under testdata/ so `go build ./...` and `go vet ./...`
// never see it.
package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"strings"
	"time"
)

type op struct {
	V   int    `json:"v"`
	Op  string `json:"op"`
	ID  int    `json:"id"`
	Job struct {
		Entry  string `json:"entry"`
		Limits struct {
			TimeoutMS int `json:"timeout_ms"`
		} `json:"limits"`
	} `json:"job"`
}

func emit(v any) {
	b, _ := json.Marshal(v)
	fmt.Println(string(b))
}

func main() {
	in := bufio.NewScanner(os.Stdin)
	in.Buffer(make([]byte, 1<<20), 1<<20)
	emit(map[string]any{"v": 0, "ev": "ready"})
	for in.Scan() {
		line := append([]byte(nil), in.Bytes()...)
		var o op
		if err := json.Unmarshal(line, &o); err != nil {
			fmt.Fprintf(os.Stderr, "fakehost: bad line: %v\n", err)
			continue
		}
		switch o.Op {
		case "shutdown":
			return
		case "job.cancel":
			// The real host answers a cancel with job.error/canceled.
			emit(map[string]any{"v": 0, "ev": "job.error", "id": o.ID, "code": "canceled",
				"message": "job canceled", "loc": nil, "ms": 1})
		case "job.start":
			// Run the job off the read loop, like the real host, so a
			// job.cancel can still be answered while a job is running.
			go handle(o, line)
		}
	}
}

func handle(o op, sent []byte) {
	emit(map[string]any{"v": 0, "ev": "job.start", "id": o.ID})
	// Echo the op exactly as received: this is how the CLI's job.start body
	// is checked against docs/RUN-01.md §4.
	emit(map[string]any{"v": 0, "ev": "out", "id": o.ID, "text": "ECHO " + string(sent)})
	start := time.Now()
	entry := o.Job.Entry
	switch {
	case strings.Contains(entry, "hang"):
		// Never answers on its own, and stays alive: only the CLI's wall
		// guard or its job.cancel can end this.
		for {
			time.Sleep(time.Hour)
		}
	case strings.Contains(entry, "big"):
		hold := make([][]byte, 0, 64)
		for i := 0; i < 1200; i++ {
			b := make([]byte, 1<<20)
			for j := range b {
				b[j] = byte(j)
			}
			hold = append(hold, b)
			if i%16 == 0 {
				time.Sleep(time.Millisecond)
			}
		}
		emit(map[string]any{"v": 0, "ev": "job.result", "id": o.ID, "ok": true,
			"ms": time.Since(start).Milliseconds(), "peak_heap_mb": 1200})
	case strings.Contains(entry, "fail"):
		emit(map[string]any{"v": 0, "ev": "job.error", "id": o.ID, "code": "unsupported-syntax:enum",
			"message": "fakehost refused it", "ms": time.Since(start).Milliseconds(),
			"loc": map[string]any{"file": entry, "line": 1, "col": 1}})
	default:
		emit(map[string]any{"v": 0, "ev": "out", "id": o.ID, "text": "hello from " + entry})
		emit(map[string]any{"v": 0, "ev": "job.result", "id": o.ID, "ok": true,
			"ms": time.Since(start).Milliseconds(), "peak_heap_mb": 3})
	}
}
