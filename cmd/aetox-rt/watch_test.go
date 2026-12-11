package main

import (
	"bytes"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

// touch writes content and pushes the file's mtime forward by ahead, so the
// tree stamp moves on a file system with coarse timestamps too. The times are
// taken from a base an hour out and never go backwards, which keeps the newest
// mtime of the tree the one that was just written.
func touch(t *testing.T, path, content string, at time.Time) {
	t.Helper()
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(path, at, at); err != nil {
		t.Fatal(err)
	}
}

// waitRuns blocks until the watcher has started want runs, and fails the test
// if it never does: a watcher that stops watching is the bug this is about.
func waitRuns(t *testing.T, mu *sync.Mutex, runs *int, want int) {
	t.Helper()
	deadline := time.Now().Add(10 * time.Second)
	for time.Now().Before(deadline) {
		mu.Lock()
		got := *runs
		mu.Unlock()
		if got >= want {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	mu.Lock()
	got := *runs
	mu.Unlock()
	t.Fatalf("watcher ran %d times, want %d", got, want)
}

// TestWatchLoopRestartsAndSurvivesAFailure is `run --watch` without a host: a
// change is a restart, a run that exits 1 is not a reason to stop, and a stop
// is exit 0.
func TestWatchLoopRestartsAndSurvivesAFailure(t *testing.T) {
	dir := t.TempDir()
	target := filepath.Join(dir, "app.mjs")
	if err := os.WriteFile(target, []byte("1"), 0o644); err != nil {
		t.Fatal(err)
	}

	// The second run fails, the way the file being edited fails to compile.
	statuses := []int{0, 1, 0, 0}
	var mu sync.Mutex
	runs := 0
	run := func() int {
		mu.Lock()
		defer mu.Unlock()
		code := 0
		if runs < len(statuses) {
			code = statuses[runs]
		}
		runs++
		return code
	}

	base := time.Now().Add(time.Hour)
	var log bytes.Buffer
	stop := make(chan struct{})
	done := make(chan int, 1)
	go func() { done <- watchLoop(dir, run, stop, &log) }()

	waitRuns(t, &mu, &runs, 1)
	touch(t, target, "2", base.Add(time.Second))
	waitRuns(t, &mu, &runs, 2)
	touch(t, target, "3", base.Add(2*time.Second))
	waitRuns(t, &mu, &runs, 3)

	close(stop)
	select {
	case code := <-done:
		if code != 0 {
			t.Fatalf("watchLoop returned %d, want 0", code)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("watchLoop did not return after stop closed")
	}
	if got := strings.Count(log.String(), "[watch] restart"); got != 2 {
		t.Fatalf("restart lines = %d, want 2, log:\n%s", got, log.String())
	}
}

// TestWatchLoopStopsWithoutWaitingForAChange pins the other end: a stop while
// nothing is happening is not a restart and not an error.
func TestWatchLoopStopsWithoutWaitingForAChange(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "app.mjs"), []byte("1"), 0o644); err != nil {
		t.Fatal(err)
	}
	ran := make(chan struct{}, 1)
	run := func() int {
		select {
		case ran <- struct{}{}:
		default:
		}
		return 0
	}
	stop := make(chan struct{})
	done := make(chan int, 1)
	go func() { done <- watchLoop(dir, run, stop, io.Discard) }()

	select {
	case <-ran:
	case <-time.After(10 * time.Second):
		t.Fatal("watcher never ran the entry")
	}
	close(stop)
	select {
	case code := <-done:
		if code != 0 {
			t.Fatalf("watchLoop returned %d, want 0", code)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("watchLoop did not return after stop closed")
	}
}
