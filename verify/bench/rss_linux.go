//go:build !windows

package main

import (
	"os"
	"strconv"
	"strings"
	"time"
)

// watch samples the RSS of the process tree under root every `every` until done
// closes, and returns the largest total it saw. /proc is read directly, as
// verify/measure.py does, so the interval costs no subprocess. The first
// sample is taken before the first tick: a run can be over in under 20 ms.
func watch(root int, every time.Duration, done <-chan struct{}) int64 {
	tick := time.NewTicker(every)
	defer tick.Stop()
	peak := treeRSS(root)
	last := peak
	for {
		select {
		case <-done:
			if last > peak {
				peak = last
			}
			return peak
		case <-tick.C:
			last = treeRSS(root)
			if last > peak {
				peak = last
			}
		}
	}
}

func procRSS(pid int) int64 {
	b, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/status")
	if err != nil {
		return 0
	}
	for _, line := range strings.Split(string(b), "\n") {
		if strings.HasPrefix(line, "VmRSS:") {
			f := strings.Fields(line)
			if len(f) >= 2 {
				kb, _ := strconv.ParseInt(f[1], 10, 64)
				return kb * 1024
			}
		}
	}
	return 0
}

func children(pid int) []int {
	b, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/task/" + strconv.Itoa(pid) + "/children")
	if err != nil {
		return nil
	}
	var out []int
	for _, f := range strings.Fields(string(b)) {
		if n, err := strconv.Atoi(f); err == nil {
			out = append(out, n)
		}
	}
	return out
}

func treeRSS(root int) int64 {
	total := int64(0)
	seen := map[int]bool{}
	queue := []int{root}
	for len(queue) > 0 {
		p := queue[0]
		queue = queue[1:]
		if seen[p] {
			continue
		}
		seen[p] = true
		total += procRSS(p)
		queue = append(queue, children(p)...)
	}
	return total
}
