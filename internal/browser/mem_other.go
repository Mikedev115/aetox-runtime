//go:build !windows

package browser

import (
	"os"
	"strconv"
	"strings"
)

// pidWorkingSetMB reads one process's resident bytes from /proc, and 0 where
// there is no procfs. The probe is a diagnostic, so a missing answer is 0.
func pidWorkingSetMB(pid int) int64 {
	b, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/statm")
	if err != nil {
		return 0
	}
	f := strings.Fields(string(b))
	if len(f) < 2 {
		return 0
	}
	pages, err := strconv.ParseInt(f[1], 10, 64)
	if err != nil {
		return 0
	}
	return pages * int64(os.Getpagesize()) / (1024 * 1024)
}
