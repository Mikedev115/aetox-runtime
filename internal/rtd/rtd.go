// Package rtd starts and talks to the aetox-rtd host process: one JSON object
// per line over stdio (docs/RUN-01.md §4).
package rtd

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

// ErrNotBuilt is returned when no aetox-rtd binary can be found.
var ErrNotBuilt = errors.New("host not found: put aetox-rt beside aetox-rt-tools, as the release archive does, or set AETOX_RTD to its path")

// Discover finds the host binary: $AETOX_RTD when set, else the one beside
// aetox-rt — the layout a release archive unpacks to — else
// target/release/aetox-rtd walking up from the working directory and then from
// this binary's directory, the layout a build tree has.
func Discover() (string, error) {
	if p := os.Getenv("AETOX_RTD"); p != "" {
		st, err := os.Stat(p)
		if err != nil {
			return "", fmt.Errorf("AETOX_RTD=%s: %v", p, err)
		}
		if st.IsDir() {
			return "", fmt.Errorf("AETOX_RTD=%s is a directory, not the host binary", p)
		}
		return p, nil
	}
	starts := make([]string, 0, 2)
	if wd, err := os.Getwd(); err == nil {
		starts = append(starts, wd)
	}
	// The binary's own directory first: a release puts the two files side by
	// side, and the directory the CLI was started from belongs to a project
	// whose files this process must not pick up as its host.
	exeDir := ""
	if exe, err := os.Executable(); err == nil {
		exeDir = hostDirOf(exe)
	}
	search := make([]string, 0, 3)
	if exeDir != "" {
		search = append(search, exeDir)
	}
	search = append(search, starts...)
	if p := discoverIn(search); p != "" {
		return p, nil
	}
	return "", ErrNotBuilt
}

// hostDirOf is the directory the host is looked for beside: the one holding the
// file the CLI was started from, with symlinks resolved. A CLI reached through a
// link (~/bin/aetox-rt, /usr/local/bin, or the `aetox-rt` a macOS archive puts
// beside `Aetox Runtime.app`) has its host beside the real binary, not the link.
func hostDirOf(exe string) string {
	if real, err := filepath.EvalSymlinks(exe); err == nil {
		exe = real
	}
	return filepath.Dir(exe)
}

// discoverIn is Discover's search over the directories it is given: the host
// beside each one, then target/release/<host> under it and each of its parents.
func discoverIn(dirs []string) string {
	// A release since the front door moved into the host ships one binary for
	// both jobs, so the CLI's own name is the second candidate: aetox-rtd is
	// kept first for an archive from before that and for $AETOX_RTD.
	for _, name := range []string{hostBin, cliBin} {
		for _, dir := range dirs {
			if cand := filepath.Join(dir, name); isFile(cand) {
				return cand
			}
		}
	}
	for _, name := range []string{hostBin, cliBin} {
		for _, dir := range dirs {
			for d := dir; ; {
				cand := filepath.Join(d, "target", "release", name)
				if isFile(cand) {
					return cand
				}
				parent := filepath.Dir(d)
				if parent == d {
					break
				}
				d = parent
			}
		}
	}
	return ""
}

func isFile(p string) bool {
	st, err := os.Stat(p)
	return err == nil && !st.IsDir()
}

// Msg is one parsed line from the host, with the raw bytes kept so the caller
// can print it verbatim.
type Msg struct {
	Raw []byte
	Ev  protocol.Event
}

// Host is one aetox-rtd process.
type Host struct {
	Path string
	PID  int
	Msgs chan Msg
	Done chan struct{}

	cmd      *exec.Cmd
	stdin    io.WriteCloser
	wmu      sync.Mutex
	waitOnce sync.Once
	waitErr  error

	// ReadErr is written by the reader goroutine before Done is closed, so it
	// is safe to read once <-Done has been received.
	ReadErr error
}

// Start launches the host. Its stderr is passed through to ours untouched.
func Start(path string) (*Host, error) {
	cmd := exec.Command(path)
	cmd.Stderr = os.Stderr
	// The front door and the host share one binary: the flag is what makes it
	// read the protocol instead of printing usage. A real aetox-rtd ignores it.
	cmd.Env = append(os.Environ(), "AETOX_RTD_MODE=host")
	setProcAttr(cmd)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start %s: %v", path, err)
	}
	h := &Host{
		Path:  path,
		PID:   cmd.Process.Pid,
		Msgs:  make(chan Msg, 256),
		Done:  make(chan struct{}),
		cmd:   cmd,
		stdin: stdin,
	}
	go h.read(stdout)
	return h, nil
}

func (h *Host) read(r io.Reader) {
	defer close(h.Done)
	br := bufio.NewReaderSize(r, 64*1024)
	for {
		line, err := br.ReadBytes('\n')
		if len(line) > 0 {
			l := bytes.TrimRight(line, "\r\n")
			if len(bytes.TrimSpace(l)) > 0 {
				var ev protocol.Event
				if jerr := json.Unmarshal(l, &ev); jerr != nil {
					// A host that writes something human on stdout is breaking §4,
					// but it must not break the run: warn on stderr and drop it.
					fmt.Fprintf(os.Stderr, "aetox-rt: host wrote a non-JSON line on stdout (protocol §4 says stderr only): %s\n",
						truncate(l, 200))
				} else {
					raw := append([]byte(nil), l...)
					h.Msgs <- Msg{Raw: raw, Ev: ev}
				}
			}
		}
		if err != nil {
			if err != io.EOF && h.ReadErr == nil {
				h.ReadErr = err
			}
			close(h.Msgs)
			return
		}
	}
}

func truncate(b []byte, n int) string {
	if len(b) <= n {
		return string(b)
	}
	return string(b[:n]) + "…"
}

// Send writes one operation line.
func (h *Host) Send(v any) error {
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	b = append(b, '\n')
	h.wmu.Lock()
	defer h.wmu.Unlock()
	_, err = h.stdin.Write(b)
	return err
}

// Kill SIGKILLs the host's whole process group, so nothing the host forked
// outlives it.
func (h *Host) Kill() {
	kill(h.cmd)
}

// ExitString describes how the host process ended, for an error message a
// person can act on. Empty while it is still running.
func (h *Host) ExitString() string {
	if h.waitErr == nil {
		return ""
	}
	return h.waitErr.Error()
}

// Wait reaps the host. Call it after <-Done so the stdout read has finished.
func (h *Host) Wait() error {
	h.waitOnce.Do(func() {
		_ = h.stdin.Close()
		h.waitErr = h.cmd.Wait()
	})
	return h.waitErr
}

// Close asks the host to shut down, then reaps it.
func (h *Host) Close(grace time.Duration) {
	_ = h.Send(protocol.ShutdownOp{V: protocol.V, Op: "shutdown"})
	select {
	case <-h.Done:
	case <-time.After(grace):
		h.Kill()
	}
	h.Wait()
}
