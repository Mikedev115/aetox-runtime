// Package audit reads and writes the replay records that sit in an audit log
// beside the host's grant decisions.
//
// The host writes one line per grant decision (rust/src/host.rs, "the audit
// log"). A decision line names the job but not what was run, so a job cannot be
// replayed from it. The Go starter appends one record line per job before it
// sends job.start:
//
//	{"kind":"job","job":1,"ts_ms":1700000000000,"clock_ms":1700000000000,
//	 "seed":42,"spec":{…docs/RUN-01.md §4…}}
//
// `aetox-rt replay <file>:<job>` reads the record back and starts the same spec
// again. Decision lines are ignored by the reader, so one file holds both.
//
// A job the system Node ran (run_node) is recorded the same way with
// "lane":"node" and no decision line at all — node makes none — and `replay`
// re-runs node from it rather than starting the host
// (docs/A1-TOOL-CONTRACT.md §5.4).
package audit

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

// KindJob is the record kind for a job that was started.
const KindJob = "job"

// The lanes a record can name. A record written before the field existed has no
// lane, and is replayed the way it always was.
const (
	// LaneIsolate is a job the runtime's own host ran.
	LaneIsolate = "isolate"
	// LaneNode is a job the system Node ran: run_node's lane.
	LaneNode = "node"
)

// Record is one replayable job.
type Record struct {
	Kind string `json:"kind"`
	Job  int    `json:"job"`
	TsMS int64  `json:"ts_ms"`
	// Lane names what ran the job: "isolate" for the runtime's own host,
	// "node" for the system Node run_node starts. It is omitted when empty, so
	// every record written before this field existed reads and replays exactly
	// as it did.
	Lane    string       `json:"lane,omitempty"`
	ClockMS int64        `json:"clock_ms,omitempty"`
	Seed    int64        `json:"seed,omitempty"`
	Spec    protocol.Job `json:"spec"`
	// MaxRSSMB is a node-lane job's resident-set cap. A host job's memory limit
	// is Spec.Limits.HeapMB; node has no heap figure to give, so the cap that
	// call ran under is kept beside the spec instead of inside it.
	MaxRSSMB int `json:"max_rss_mb,omitempty"`
}

// WriteJob appends one record line for a job about to be started. The file is
// created with its parent directory; a failure is returned so the caller can
// decide whether the job runs anyway.
func WriteJob(path string, job int, spec protocol.Job) error {
	return WriteJobLane(path, job, spec, "", 0)
}

// WriteJobLane is WriteJob with the lane that ran the job named on the record,
// and the resident-set cap a node-lane job was given. lane "" and maxRSSMB 0
// write the same bytes WriteJob always has.
func WriteJobLane(path string, job int, spec protocol.Job, lane string, maxRSSMB int) error {
	if path == "" {
		return nil
	}
	rec := Record{Kind: KindJob, Job: job, TsMS: time.Now().UnixMilli(), Lane: lane, Spec: spec, MaxRSSMB: maxRSSMB}
	if spec.Deterministic != nil {
		rec.ClockMS, rec.Seed = spec.Deterministic.ClockMS, spec.Deterministic.Seed
	}
	return Append(path, rec)
}

// Append writes one JSON line to path, creating the file and its directory.
func Append(path string, v any) error {
	if path == "" {
		return nil
	}
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	if dir := filepath.Dir(path); dir != "" && dir != "." {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return err
		}
	}
	f, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o644)
	if err != nil {
		return err
	}
	defer f.Close()
	_, err = f.Write(append(b, '\n'))
	return err
}

// Find returns the last record for job in path. Decision lines and records for
// other jobs are skipped.
func Find(path string, job int) (*Record, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	var found *Record
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 64*1024), 16*1024*1024)
	line := 0
	for sc.Scan() {
		line++
		var probe struct {
			Kind string `json:"kind"`
			Job  int    `json:"job"`
		}
		if json.Unmarshal(sc.Bytes(), &probe) != nil {
			continue
		}
		if probe.Kind != KindJob || probe.Job != job {
			continue
		}
		var rec Record
		if err := json.Unmarshal(sc.Bytes(), &rec); err != nil {
			return nil, fmt.Errorf("%s:%d: %v", path, line, err)
		}
		found = &rec
	}
	if err := sc.Err(); err != nil {
		return nil, err
	}
	if found == nil {
		return nil, fmt.Errorf("no job record for job %d in %s", job, path)
	}
	return found, nil
}
