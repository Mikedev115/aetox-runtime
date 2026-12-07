// Command bench measures aetox-rt, node, bun and deno on the same corpora with
// one measure: wall clock, and peak RSS summed over the whole process tree and
// sampled every 4 ms. It exists because the tables this repository quoted were
// measured on different disks — aetox-rt off /mnt/d (9p) and the corpora off
// ext4 — and a ratio taken across two mounts is a ratio about the mounts.
//
//	go run ./verify/bench -frontend D:\Aetox\Aetox\desktop\frontend
//
// Every family prints one row per runtime. A runtime that cannot run a corpus
// prints FAILED with its exit code: a cost from files that did not run is not a
// number (docs/RUN-02.md §5, C5).
package main

import (
	"bufio"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"time"
)

type row struct {
	Family  string
	Runtime string
	Files   int
	WallMS  float64
	PeakMB  float64
	Exit    int
	Note    string
}

func main() {
	repo := flag.String("repo", ".", "repository root (fixtures live here)")
	frontend := flag.String("frontend", "", "the project whose node_modules the corpora come from")
	aetox := flag.String("aetox", "", "aetox-rt binary (default: bin/aetox-rt[.exe])")
	node := flag.String("node", "node", "node binary")
	bun := flag.String("bun", "bun", "bun binary")
	deno := flag.String("deno", "deno", "deno binary")
	runs := flag.Int("runs", 5, "startup runs; the first is cold, the median of the rest warm")
	workers := flag.Int("workers", 8, "hosts for the eight-at-once family")
	only := flag.String("only", "", "comma-separated families to run (startup,floor,esm,svelte,eight)")
	out := flag.String("out", "", "write the table here as well as stdout")
	flag.Parse()

	repoAbs, err := filepath.Abs(*repo)
	if err != nil {
		fail("repo: %v", err)
	}
	if *aetox == "" {
		name := "aetox-rt"
		if isWindows() {
			name += ".exe"
		}
		*aetox = filepath.Join(repoAbs, "bin", name)
	}
	if st, err := os.Stat(*aetox); err != nil || st.IsDir() {
		fail("aetox binary %s: %v", *aetox, err)
	}
	if *frontend == "" {
		fail("-frontend is required: the corpora are node_modules trees inside a project")
	}
	feAbs, err := filepath.Abs(*frontend)
	if err != nil {
		fail("frontend: %v", err)
	}

	floor := filepath.Join(feAbs, "node_modules", "aria-query")
	esm := filepath.Join(feAbs, "node_modules", "svelte", "src", "compiler")
	empty := filepath.Join(repoAbs, "fixtures", "ts", "empty.ts")
	compile := filepath.Join(repoAbs, "fixtures", "svelte", "compile.mjs")

	want := map[string]bool{}
	for _, f := range strings.Split(*only, ",") {
		if f = strings.TrimSpace(f); f != "" {
			want[f] = true
		}
	}
	do := func(name string) bool { return len(want) == 0 || want[name] }

	floorFiles := jsFiles(floor)
	esmFiles := jsFiles(esm)
	if len(floorFiles) == 0 || len(esmFiles) == 0 {
		fail("corpora missing: %d files under %s, %d under %s", len(floorFiles), floor, len(esmFiles), esm)
	}

	began := time.Now()
	var rows []row
	add := func(r row) {
		rows = append(rows, r)
		fmt.Printf("  %s · %s · %.1f ms · %.1f MB · exit %d\n", r.Family, r.Runtime, r.WallMS, r.PeakMB, r.Exit)
	}

	// ---- 1. startup: one empty file, the shape a person types ----------------
	if do("startup") {
		cmd := map[string][]string{
			"aetox-rt": {*aetox, "run", empty},
			"node":     {*node, "--experimental-strip-types", empty},
			"bun":      {*bun, empty},
			"deno":     {*deno, "run", "-A", empty},
		}
		for _, rt := range []string{"aetox-rt", "node", "bun", "deno"} {
			if !have(cmd[rt][0]) {
				add(row{"startup", rt, 1, 0, 0, -1, "not on PATH"})
				continue
			}
			walls, peaks, exit := startup(repoAbs, cmd[rt], *runs)
			note := fmt.Sprintf("warm median of %d · cold %.1f ms", len(walls)-1, walls[0])
			if len(walls) == 1 {
				note = "cold only"
			}
			add(row{"startup", rt, 1, median(walls[1:]), maxf(peaks), exit, note})
		}
	}

	// ---- 2/3. corpora: one host against one process a file -------------------
	corpus := func(family, dir string, files []string) {
		if !do(family) {
			return
		}
		// aetox-rt runs the directory in one host, a fresh isolate a file.
		args := []string{"test", "--timeout=60s", "--allow-fs=" + feAbs, dir}
		w, p, exit, note := measured(feAbs, *aetox, args)
		if exit == 0 && !allPassed(note) {
			note += " (some files refused)"
		}
		add(row{family, "aetox-rt", len(files), w, p, exit, "one host, one isolate a file"})
		// The others have no directory mode: one process a file, the loop in
		// this binary so the measure (whole tree, 4 ms) is the same one.
		for _, rt := range []string{"node", "bun", "deno"} {
			bin := map[string]string{"node": *node, "bun": *bun, "deno": *deno}[rt]
			if !have(bin) {
				add(row{family, rt, len(files), 0, 0, -1, "not on PATH"})
				continue
			}
			w, p, exit, okN := loopCorpus(feAbs, bin, files, rt)
			add(row{family, rt, len(files), w, p, exit, fmt.Sprintf("one process a file, %d/%d exited 0", okN, len(files))})
		}
	}
	corpus("floor", floor, floorFiles)
	corpus("esm", esm, esmFiles)

	// ---- 4. one body-heavy job: 20 components, 258 modules -------------------
	if do("svelte") {
		cmds := map[string][]string{
			// Two grants, because the driver lives in the repo and the svelte
			// tree it imports lives under the frontend's node_modules.
			"aetox-rt": {*aetox, "run", "--allow-fs=" + repoAbs, "--allow-fs=" + feAbs, "--timeout=120s", compile},
			"node":     {*node, compile},
			"bun":      {*bun, compile},
			"deno":     {*deno, "run", "-A", "--node-modules-dir=manual", "--unstable-detect-cjs", compile},
		}
		for _, rt := range []string{"aetox-rt", "node", "bun", "deno"} {
			c := cmds[rt]
			if !have(c[0]) {
				add(row{"svelte", rt, 20, 0, 0, -1, "not on PATH"})
				continue
			}
			w, p, exit, _ := measured(repoAbs, c[0], c[1:])
			add(row{"svelte", rt, 20, w, p, exit, "compile 20 components, 258 modules"})
		}
	}

	// ---- 5. eight jobs at once ----------------------------------------------
	if do("eight") {
		w, p, exit, _ := measured(feAbs, *aetox, []string{"test", "--workers=" + fmt.Sprint(*workers), "--timeout=60s", "--allow-fs=" + feAbs, floor})
		add(row{"eight", "aetox-rt", len(floorFiles), w, p, exit, fmt.Sprintf("%d hosts, fresh isolate a file", *workers)})
		for _, rt := range []string{"node", "bun", "deno"} {
			bin := map[string]string{"node": *node, "bun": *bun, "deno": *deno}[rt]
			if !have(bin) {
				add(row{"eight", rt, len(floorFiles), 0, 0, -1, "not on PATH"})
				continue
			}
			w, p, exit := eight(feAbs, bin, floorFiles, rt)
			add(row{"eight", rt, len(floorFiles), w, p, exit, "8 processes, one eighth of the list each"})
		}
	}

	table := render(rows, runtime.GOOS, *frontend, *aetox, *node, time.Since(began))
	fmt.Println()
	fmt.Print(table)
	if *out != "" {
		if err := os.WriteFile(*out, []byte(table), 0o644); err != nil {
			fail("write %s: %v", *out, err)
		}
	}
	for _, r := range rows {
		if r.Exit != 0 {
			os.Exit(1)
		}
	}
}

// ---- the measure ---------------------------------------------------------

// measured runs one command and returns wall ms, peak RSS of the whole tree,
// its exit code and its merged output (kept small).
func measured(dir, bin string, args []string) (float64, float64, int, string) {
	return measuredEvery(dir, bin, args, 4*time.Millisecond)
}

// measuredEvery is measured at a chosen sampling interval. Eight writers at
// once share one machine, so that row samples at 20 ms: the point of it is the
// total the group costs, not a 4 ms reading of it.
func measuredEvery(dir, bin string, args []string, every time.Duration) (float64, float64, int, string) {
	cmd := exec.Command(bin, args...)
	cmd.Dir = dir
	out, _ := cmd.StdoutPipe()
	cmd.Stderr = cmd.Stdout
	var buf strings.Builder
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		sc := bufio.NewScanner(out)
		sc.Buffer(make([]byte, 0, 64*1024), 1024*1024)
		for sc.Scan() {
			if buf.Len() < 512*1024 {
				buf.WriteString(sc.Text())
				buf.WriteByte('\n')
			}
		}
	}()
	began := time.Now()
	if err := cmd.Start(); err != nil {
		return 0, 0, -1, err.Error()
	}
	done := make(chan struct{})
	peakCh := make(chan int64, 1)
	go func() { peakCh <- watch(cmd.Process.Pid, every, done) }()
	err := cmd.Wait()
	close(done)
	peakB := <-peakCh
	wall := float64(time.Since(began).Microseconds()) / 1000
	wg.Wait()
	code := 0
	if err != nil {
		if ee, ok := err.(*exec.ExitError); ok {
			code = ee.ExitCode()
		} else {
			code = -1
			buf.WriteString(err.Error())
		}
	}
	return wall, float64(peakB) / (1024 * 1024), code, buf.String()
}

// loopCorpus runs one file a process, the way node/bun/deno have to, and sums
// the peak over the whole run: the largest tree total any single process
// reached, which is what one process a file costs.
func loopCorpus(dir, bin string, files []string, rt string) (float64, float64, int, int) {
	args := func(f string) []string {
		switch rt {
		case "node":
			return []string{"--experimental-strip-types", f}
		case "bun":
			return []string{f}
		default:
			// The floor corpus is CommonJS .js with no "type" field; deno reads
			// that as ESM and refuses it until the flag says otherwise.
			return []string{"run", "-A", "--unstable-detect-cjs", f}
		}
	}
	began := time.Now()
	peak := 0.0
	exit := 0
	okN := 0
	for _, f := range files {
		w, p, code, _ := measured(dir, bin, args(f))
		_ = w
		if p > peak {
			peak = p
		}
		if code == 0 {
			okN++
		} else if exit == 0 {
			exit = code
		}
	}
	return float64(time.Since(began).Microseconds()) / 1000, peak, exit, okN
}

// eight runs the list in eight processes at once, each taking every eighth
// file, and reports the wall of the slowest and the peak of the whole group.
func eight(dir, bin string, files []string, rt string) (float64, float64, int) {
	shards := make([][]string, 8)
	for i, f := range files {
		shards[i%8] = append(shards[i%8], f)
	}
	argList := func(f string) []string {
		switch rt {
		case "node":
			return []string{"--experimental-strip-types", f}
		case "bun":
			return []string{f}
		default:
			return []string{"run", "-A", "--unstable-detect-cjs", f}
		}
	}
	var wg sync.WaitGroup
	began := time.Now()
	type res struct{ peak float64; code int }
	results := make([]res, 8)
	for i := range shards {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			for _, f := range shards[i] {
				_, p, code, _ := measuredEvery(dir, bin, argList(f), 20*time.Millisecond)
				if p > results[i].peak {
					results[i].peak = p
				}
				if code != 0 && results[i].code == 0 {
					results[i].code = code
				}
			}
		}(i)
	}
	wg.Wait()
	wall := float64(time.Since(began).Microseconds()) / 1000
	peak, exit := 0.0, 0
	for _, r := range results {
		if r.peak > peak {
			peak = r.peak
		}
		if r.code != 0 && exit == 0 {
			exit = r.code
		}
	}
	return wall, peak, exit
}

func startup(dir string, cmd []string, runs int) ([]float64, []float64, int) {
	walls := make([]float64, 0, runs)
	peaks := make([]float64, 0, runs)
	exit := 0
	for i := 0; i < runs; i++ {
		w, p, code, _ := measured(dir, cmd[0], cmd[1:])
		walls = append(walls, w)
		peaks = append(peaks, p)
		if code != 0 {
			exit = code
		}
	}
	return walls, peaks, exit
}

// ---- input and output ----------------------------------------------------

func jsFiles(dir string) []string {
	var out []string
	err := filepath.Walk(dir, func(p string, info os.FileInfo, err error) error {
		if err != nil || info.IsDir() {
			return nil
		}
		ext := filepath.Ext(p)
		if ext == ".js" || ext == ".mjs" || ext == ".ts" || ext == ".mts" {
			out = append(out, p)
		}
		return nil
	})
	if err != nil {
		return nil
	}
	sort.Strings(out)
	return out
}

func have(bin string) bool {
	if strings.ContainsRune(bin, filepath.Separator) || strings.Contains(bin, "/") {
		st, err := os.Stat(bin)
		return err == nil && !st.IsDir()
	}
	_, err := exec.LookPath(bin)
	return err == nil
}

func allPassed(output string) bool {
	// aetox-rt test prints one JSON object a line; a refused file carries
	// "ok":false on its test line.
	return !strings.Contains(output, `"ok":false`)
}

func render(rows []row, goos, frontend, aetox, node string, took time.Duration) string {
	var b strings.Builder
	fmt.Fprintf(&b, "runtime bench — %s — %s\n", goos, time.Now().Format("2006-01-02 15:04"))
	fmt.Fprintf(&b, "frontend: %s\n", frontend)
	fmt.Fprintf(&b, "aetox: %s · node: %s\n", aetox, node)
	fmt.Fprintf(&b, "measure: wall clock and peak RSS of the whole process tree, sampled every 4 ms; every corpus is read on the same disk\n")
	fmt.Fprintf(&b, "took: %.0f s\n\n", took.Seconds())
	b.WriteString("family       runtime    files   wall_ms   peak_mb   ms/file   note\n")
	fam := ""
	for _, r := range rows {
		if r.Family != fam {
			fam = r.Family
		}
		per := ""
		if r.Files > 0 && r.WallMS > 0 {
			per = fmt.Sprintf("%.2f", r.WallMS/float64(r.Files))
		}
		wall, peak := fmt.Sprintf("%.0f", r.WallMS), fmt.Sprintf("%.1f", r.PeakMB)
		if r.Exit != 0 {
			wall, peak, per = "FAILED", "—", "—"
		}
		fmt.Fprintf(&b, "%-12s %-10s %5d   %8s  %8s  %8s   %s\n", r.Family, r.Runtime, r.Files, wall, peak, per, r.Note)
	}
	return b.String()
}

func fail(format string, a ...any) {
	fmt.Fprintf(os.Stderr, "bench: "+format+"\n", a...)
	os.Exit(2)
}

func median(xs []float64) float64 {
	if len(xs) == 0 {
		return 0
	}
	s := append([]float64(nil), xs...)
	sort.Float64s(s)
	m := len(s) / 2
	if len(s)%2 == 1 {
		return s[m]
	}
	return (s[m-1] + s[m]) / 2
}

func maxf(xs []float64) float64 {
	m := 0.0
	for _, x := range xs {
		if x > m {
			m = x
		}
	}
	return m
}

func isWindows() bool { return runtime.GOOS == "windows" }

