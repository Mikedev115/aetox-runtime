package units

import (
	"testing"
	"time"
)

func TestDuration(t *testing.T) {
	ok := map[string]time.Duration{
		"500ms": 500 * time.Millisecond,
		"1s":    time.Second,
		"30s":   30 * time.Second,
		"2m":    2 * time.Minute,
	}
	for in, want := range ok {
		got, err := Duration(in)
		if err != nil || got != want {
			t.Errorf("Duration(%q) = %v, %v; want %v", in, got, err, want)
		}
	}
	for _, bad := range []string{"", "1", "30", "-1s", "soon"} {
		if _, err := Duration(bad); err == nil {
			t.Errorf("Duration(%q) accepted, want an error", bad)
		}
	}
}

func TestSizeMB(t *testing.T) {
	ok := map[string]int64{
		"0":      0,
		"64MB":   64,
		"256MB":  256,
		"1GB":    1024,
		"512MiB": 512,
		"64":     64,
	}
	for in, want := range ok {
		got, err := SizeMB(in)
		if err != nil || got != want {
			t.Errorf("SizeMB(%q) = %d, %v; want %d", in, got, err, want)
		}
	}
	for _, bad := range []string{"", "MB", "-1MB", "lots"} {
		if _, err := SizeMB(bad); err == nil {
			t.Errorf("SizeMB(%q) accepted, want an error", bad)
		}
	}
}
