package main

import (
	"fmt"
	"io"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"

	"github.com/aetox/aetox-runtime/internal/dev"
)

// watchPoll is how often `run --watch` walks the tree, and watchQuiet how long
// it must be still before that is called one change: an editor's
// write-rename-write is three events and one save. The poll is the cost — one
// walk each time — so it is the slower of the two; anything under a third of a
// second is under a person's patience.
const (
	watchPoll  = 200 * time.Millisecond
	watchQuiet = 100 * time.Millisecond
)

// watchLoop runs once, then once more after every change under root, until
// stop closes. It returns the process exit status: 0, because Ctrl+C is how a
// watch is meant to end and not a failure.
//
// run's own status is deliberately dropped. A run that throws or exits
// non-zero is the thing being watched for — the person is editing the file
// that throws — so the watcher prints that run's terminal line and waits for
// the next save. The tree is stamped before the run, not after, so a change
// made while a run is in flight is still one pending restart, not a lost one.
func watchLoop(root string, run func() int, stop <-chan struct{}, log io.Writer) int {
	stamp := dev.TreeStamp(root)
	run()
	for {
		next, ok := waitChange(root, stamp, stop)
		if !ok {
			return 0
		}
		stamp = next
		fmt.Fprintln(log, "[watch] restart")
		run()
	}
}

// waitChange blocks until the tree under root has moved from base and then
// stood still for watchQuiet, and answers the stamp it settled at. ok is false
// when stop closed first. Changes that land while it waits for the quiet
// window move the stamp again, so a burst costs one restart and not one per
// file.
func waitChange(root string, base time.Time, stop <-chan struct{}) (time.Time, bool) {
	for {
		if stopped(stop) {
			return base, false
		}
		time.Sleep(watchPoll)
		cur := dev.TreeStamp(root)
		if cur.Equal(base) {
			continue
		}
		for {
			if stopped(stop) {
				return base, false
			}
			time.Sleep(watchQuiet)
			next := dev.TreeStamp(root)
			if next.Equal(cur) {
				return cur, true
			}
			cur = next
		}
	}
}

func stopped(stop <-chan struct{}) bool {
	select {
	case <-stop:
		return true
	default:
		return false
	}
}

// watchRun is `run --watch`: the entry runs on a host of its own each time, so
// a module the last run loaded is read from disk again, and the exit status is
// only ever 0 — the run that was watched did not have one to give back.
//
// SIGTERM is watched beside SIGINT for the platforms that send it; on Windows
// only Ctrl+C arrives, and Go delivers it as os.Interrupt.
func watchRun(c common, cwd, rtdPath, entry string, argv []string) int {
	root := filepath.Dir(entry)
	if !filepath.IsAbs(root) {
		root = filepath.Join(cwd, root)
	}
	stop := make(chan struct{})
	run := func() int {
		term := execJob(c, cwd, rtdPath, entry, argv, "")
		if stopped(stop) {
			// Ctrl+C took the host down with it. That is how the watch was
			// asked to end, not a run that failed, so nothing is reported.
			return 0
		}
		printTerminal(term)
		return jobExit("run", term)
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(sig)
	go func() {
		<-sig
		close(stop)
	}()
	return watchLoop(root, run, stop, os.Stderr)
}
