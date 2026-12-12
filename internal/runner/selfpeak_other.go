//go:build !windows

package runner

import (
	"os"
	"strconv"
	"strings"
)

// selfPeakRSSMB is this process's high-water resident set, in MB. Linux answers
// from VmHWM; on a system without procfs there is no high-water mark to read
// and the answer is 0 rather than a guess.
func selfPeakRSSMB() int64 {
	b, err := os.ReadFile("/proc/self/status")
	if err != nil {
		return 0
	}
	for _, line := range strings.Split(string(b), "\n") {
		if !strings.HasPrefix(line, "VmHWM:") {
			continue
		}
		f := strings.Fields(line)
		if len(f) < 2 {
			break
		}
		kb, err := strconv.ParseInt(f[1], 10, 64)
		if err != nil {
			break
		}
		return kb / 1024
	}
	return 0
}
