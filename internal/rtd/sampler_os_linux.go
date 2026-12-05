//go:build linux

package rtd

import "os"

var pageSize = os.Getpagesize()

// openFile is os.Open, named separately so readRSS stays a pure read loop.
func openFile(path string) (*os.File, error) { return os.Open(path) }
