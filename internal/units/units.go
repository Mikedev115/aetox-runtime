// Package units parses the duration and size spellings the CLI flags accept.
package units

import (
	"fmt"
	"strconv"
	"strings"
	"time"
)

// Duration parses "500ms", "1s", "30s".
func Duration(s string) (time.Duration, error) {
	d, err := time.ParseDuration(strings.TrimSpace(s))
	if err != nil {
		return 0, fmt.Errorf("bad duration %q, want 500ms, 1s or 30s", s)
	}
	if d < 0 {
		return 0, fmt.Errorf("bad duration %q: must not be negative", s)
	}
	return d, nil
}

// SizeMB parses "64MB", "256MB", "1GB" or "0". A bare number means MB.
func SizeMB(s string) (int64, error) {
	t := strings.TrimSpace(strings.ToUpper(s))
	if t == "" {
		return 0, fmt.Errorf("bad size %q, want 64MB, 256MB or 0", s)
	}
	scale := 1.0
	num := t
	switch {
	case strings.HasSuffix(t, "TIB"), strings.HasSuffix(t, "TB"):
		scale = 1024 * 1024
		num = strings.TrimSuffix(strings.TrimSuffix(t, "TIB"), "TB")
	case strings.HasSuffix(t, "GIB"), strings.HasSuffix(t, "GB"):
		scale = 1024
		num = strings.TrimSuffix(strings.TrimSuffix(t, "GIB"), "GB")
	case strings.HasSuffix(t, "MIB"), strings.HasSuffix(t, "MB"):
		num = strings.TrimSuffix(strings.TrimSuffix(t, "MIB"), "MB")
	case strings.HasSuffix(t, "KIB"), strings.HasSuffix(t, "KB"):
		scale = 1.0 / 1024
		num = strings.TrimSuffix(strings.TrimSuffix(t, "KIB"), "KB")
	}
	v, err := strconv.ParseFloat(strings.TrimSpace(num), 64)
	if err != nil {
		return 0, fmt.Errorf("bad size %q, want 64MB, 256MB or 0", s)
	}
	if v < 0 {
		return 0, fmt.Errorf("bad size %q: must not be negative", s)
	}
	return int64(v * scale), nil
}
