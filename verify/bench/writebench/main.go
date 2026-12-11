// writebench: copy a tree with os.WriteFile, N workers, and print what the copy
// cost per file.
//
// It is the control for the extractor's wall: the same tree, the same disk, no
// inflate and no hardlink pass — only the writes an extractor cannot avoid. Both
// numbers are then per file against the same count.
//
//	writebench -src <dir> -dst <dir> -workers 8
//	files=14766 bytes=141127289 ms=1823 us_per_file=123
package main

import (
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

func main() {
	src := flag.String("src", "", "directory to copy from")
	dst := flag.String("dst", "", "directory to copy into (created; should be on the same disk)")
	workers := flag.Int("workers", 8, "goroutines doing the writing")
	flag.Parse()
	if *src == "" || *dst == "" || *workers < 1 {
		fmt.Fprintln(os.Stderr, "usage: writebench -src DIR -dst DIR -workers N")
		os.Exit(2)
	}

	start := time.Now()

	// One list first, so every worker sees the same set and the directories can
	// be made once, before any file lands in them.
	list := make([]string, 0, 16384)
	err := filepath.WalkDir(*src, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if !d.Type().IsRegular() {
			return nil
		}
		rel, err := filepath.Rel(*src, p)
		if err != nil {
			return err
		}
		// WalkDir cannot leave src, so this never fires; it is here so a path
		// written to dst can only ever be src's own tree.
		if rel == ".." || strings.HasPrefix(rel, ".."+string(os.PathSeparator)) || filepath.IsAbs(rel) {
			return fmt.Errorf("%s is outside %s", p, *src)
		}
		list = append(list, rel)
		return nil
	})
	if err != nil {
		fmt.Fprintf(os.Stderr, "writebench: scan %s: %v\n", *src, err)
		os.Exit(1)
	}
	sort.Strings(list) // WalkDir is lexical already; a copy's order should not depend on that

	dirs := make(map[string]struct{}, len(list)/4)
	for _, rel := range list {
		dirs[filepath.Dir(rel)] = struct{}{}
	}
	dirList := make([]string, 0, len(dirs))
	for d := range dirs {
		dirList = append(dirList, d)
	}
	sort.Strings(dirList)
	for _, d := range dirList {
		if err := os.MkdirAll(filepath.Join(*dst, d), 0o755); err != nil {
			fmt.Fprintf(os.Stderr, "writebench: mkdir %s: %v\n", filepath.Join(*dst, d), err)
			os.Exit(1)
		}
	}

	var (
		mu       sync.Mutex
		firstErr error
		files    int64
		bytes    int64
	)
	fail := func(err error) {
		mu.Lock()
		if firstErr == nil {
			firstErr = err
		}
		mu.Unlock()
	}

	jobs := make(chan string, *workers*8)
	var wg sync.WaitGroup
	for i := 0; i < *workers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for rel := range jobs {
				data, err := os.ReadFile(filepath.Join(*src, rel))
				if err != nil {
					fail(err)
					continue
				}
				if err := os.WriteFile(filepath.Join(*dst, rel), data, 0o644); err != nil {
					fail(err)
					continue
				}
				atomic.AddInt64(&files, 1)
				atomic.AddInt64(&bytes, int64(len(data)))
			}
		}()
	}
	for _, rel := range list {
		jobs <- rel
	}
	close(jobs)
	wg.Wait()

	if firstErr != nil {
		fmt.Fprintf(os.Stderr, "writebench: copy: %v\n", firstErr)
		os.Exit(1)
	}

	elapsed := time.Since(start)
	var perFile int64
	if files > 0 {
		perFile = elapsed.Microseconds() / files
	}
	fmt.Printf("files=%d bytes=%d ms=%d us_per_file=%d\n", files, bytes, elapsed.Milliseconds(), perFile)
}
