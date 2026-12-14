package main

import (
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/bundle"
	"github.com/aetox/aetox-runtime/internal/rtd"
)

// The trailer a compiled program carries, at the very end of the file:
//
//	<host binary bytes><magic 9 bytes><u64 LE payload length><payload>
//	<u64 LE payload length><magic 9 bytes>
//
// The footer repeats the header so the host finds the trailer from the file's
// last 17 bytes. Without it the length sits before the payload, and a host with
// no trailer had to read its whole 60 MB executable backwards to learn that.
//
// The host reads it back with std::env::current_exe() when it starts with no
// arguments, and runs the payload through the same path `run` uses
// (rust/src/sea.rs). SEAMagic and seaVersion are the Rust side's constants
// spelled again here; they are one wire format, so they move together.
const (
	SEAMagic   = "AETOXSEA\x00"
	seaVersion = 1
)

// encodeSeaPayload is the payload of a compiled program: a one-byte version,
// the entry's file name and its directory as length-prefixed UTF-8, then the
// bundled source. The directory is what makes a relative require inside the
// program resolve against the place it was compiled from, since the bundle may
// still reach for the filesystem at run time (`require(variable)`, an asset
// read by path) that no bundler could inline.
func encodeSeaPayload(name, dir string, source []byte) []byte {
	size := 1 + 4 + len(name) + 4 + len(dir) + len(source)
	buf := make([]byte, 0, size)
	buf = append(buf, seaVersion)
	var n [4]byte
	binary.LittleEndian.PutUint32(n[:], uint32(len(name)))
	buf = append(buf, n[:]...)
	buf = append(buf, name...)
	binary.LittleEndian.PutUint32(n[:], uint32(len(dir)))
	buf = append(buf, n[:]...)
	buf = append(buf, dir...)
	buf = append(buf, source...)
	return buf
}

// cmdCompile turns one entry into a self-contained executable: the host binary
// with the program bundled in and a trailer naming where it came from. Running
// the result is `aetox-rt run <entry>` with the source no longer needed.
func cmdCompile(args []string) int {
	// The flags may sit on either side of the entry — `compile app.mjs -o
	// app.exe` is how the command is written in every example — so this parse
	// does not stop at the first positional the way flag.Parse does.
	var (
		out      string
		host     string
		minify   bool
		entryArg string
	)
	for i := 0; i < len(args); i++ {
		a := args[i]
		// The separate name of a flag is the next argument; the `=value`
		// spellings are matched by their own cases below.
		value := func() (string, bool) {
			if i+1 >= len(args) {
				return "", false
			}
			i++
			return args[i], true
		}
		switch {
		case a == "-o" || a == "--out":
			v, ok := value()
			if !ok {
				failf("compile: %s wants a path", a)
				return 2
			}
			out = v
		case strings.HasPrefix(a, "--out=") || strings.HasPrefix(a, "-o="):
			out = a[strings.IndexByte(a, '=')+1:]
		case a == "--host":
			v, ok := value()
			if !ok {
				failf("compile: --host wants a path")
				return 2
			}
			host = v
		case strings.HasPrefix(a, "--host="):
			host = a[len("--host="):]
		case a == "--minify":
			minify = true
		case a == "--":
			rest := args[i+1:]
			if len(rest) != 1 || entryArg != "" {
				failf("compile: want exactly one <entry.js|.mjs|.ts>")
				return 2
			}
			entryArg = rest[0]
			i = len(args)
		case strings.HasPrefix(a, "-") && a != "-":
			failf("compile: flag provided but not defined: %s", a)
			return 2
		default:
			if entryArg != "" {
				failf("compile: want exactly one <entry.js|.mjs|.ts>")
				return 2
			}
			entryArg = a
		}
	}
	if entryArg == "" {
		failf("compile: want exactly one <entry.js|.mjs|.ts>")
		return 2
	}
	entry, err := filepath.Abs(entryArg)
	if err != nil {
		failf("compile: %v", err)
		return 2
	}
	st, err := os.Stat(entry)
	if err != nil {
		failf("compile: %v", err)
		return 2
	}
	if st.IsDir() {
		failf("compile: %s is a directory; name the entry file", entry)
		return 2
	}
	if host == "" {
		if host, err = rtd.Discover(); err != nil {
			failf("%v", err)
			return 2
		}
	}
	hostAbs, err := filepath.Abs(host)
	if err != nil {
		failf("compile: %v", err)
		return 2
	}
	if st, err := os.Stat(hostAbs); err != nil || st.IsDir() {
		failf("compile: host binary %s is not a file", hostAbs)
		return 2
	}
	if out == "" {
		base := filepath.Base(entry)
		base = base[:len(base)-len(filepath.Ext(base))]
		out = base
		if runtime.GOOS == "windows" {
			out += ".exe"
		}
	}
	outAbs, err := filepath.Abs(out)
	if err != nil {
		failf("compile: %v", err)
		return 2
	}
	// The host is read, never written: compiling over it would destroy the
	// runtime that has to run the result.
	if sameFile(hostAbs, outAbs) {
		failf("compile: -o names the host binary itself (%s); choose another path", outAbs)
		return 2
	}

	start := time.Now()
	tmp, err := os.MkdirTemp("", "aetox-compile-")
	if err != nil {
		failf("compile: %v", err)
		return 2
	}
	defer os.RemoveAll(tmp)
	bundlePath := filepath.Join(tmp, "program.mjs")
	if _, err := bundle.BuildProgram(bundle.Options{
		Root:   filepath.Dir(entry),
		Store:  filepath.Dir(entry),
		Rtd:    hostAbs,
		Minify: minify,
	}, entry, bundlePath); err != nil {
		failf("compile: %v", err)
		return 1
	}
	source, err := os.ReadFile(bundlePath)
	if err != nil {
		failf("compile: %v", err)
		return 1
	}

	payload := encodeSeaPayload(filepath.Base(entry), filepath.Dir(entry), source)
	n, err := writeSea(hostAbs, outAbs, payload)
	if err != nil {
		failf("compile: %v", err)
		return 1
	}
	line, merr := json.Marshal(struct {
		V       int    `json:"v"`
		Ev      string `json:"ev"`
		OK      bool   `json:"ok"`
		Out     string `json:"out"`
		Entry   string `json:"entry"`
		Program int    `json:"program_bytes"`
		Bytes   int64  `json:"bytes"`
		MS      int64  `json:"ms"`
		Runtime string `json:"runtime"`
	}{protocolV, "compile.result", true, outAbs, entry, len(payload), n, time.Since(start).Milliseconds(), runtimeTag()})
	if merr != nil {
		failf("compile: %v", merr)
		return 2
	}
	fmt.Fprintln(os.Stdout, string(line))
	fmt.Fprintf(os.Stderr, "aetox-rt compile: %s -> %s (%d bytes, program %d bytes)\n", entry, outAbs, n, len(payload))
	return 0
}

// writeSea copies the host binary and appends the trailer, in one pass so a
// release-sized host is never held in memory twice.
func writeSea(host, out string, payload []byte) (int64, error) {
	src, err := os.Open(host)
	if err != nil {
		return 0, err
	}
	defer src.Close()
	dst, err := os.OpenFile(out, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o755)
	if err != nil {
		return 0, err
	}
	n, err := io.Copy(dst, src)
	if err != nil {
		dst.Close()
		return 0, err
	}
	var tail []byte
	tail = append(tail, SEAMagic...)
	var l [8]byte
	binary.LittleEndian.PutUint64(l[:], uint64(len(payload)))
	tail = append(tail, l[:]...)
	tail = append(tail, payload...)
	tail = append(tail, l[:]...)
	tail = append(tail, SEAMagic...)
	if _, err := dst.Write(tail); err != nil {
		dst.Close()
		return 0, err
	}
	if err := dst.Close(); err != nil {
		return 0, err
	}
	n += int64(len(tail))
	// On Windows the mode above is inert; elsewhere it is what makes the file
	// runnable at all.
	if err := os.Chmod(out, 0o755); err != nil {
		return 0, err
	}
	return n, nil
}

// sameFile reports whether two paths name the same file, whether or not the
// output exists yet.
func sameFile(a, b string) bool {
	if filepath.Clean(a) == filepath.Clean(b) {
		return true
	}
	ai, err := os.Stat(a)
	if err != nil {
		return false
	}
	bi, err := os.Stat(b)
	if err != nil {
		return false
	}
	return os.SameFile(ai, bi)
}
