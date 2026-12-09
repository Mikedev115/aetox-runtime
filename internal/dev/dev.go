// Package dev serves a project the way `vite dev` does, without Node: the
// build the user already trusts runs on every change, and the page reloads
// itself. Full reload, not HMR — a Svelte component's HMR needs Svelte's own
// client runtime, and that is a separate ticket (docs/adr/0003 §3).
package dev

import (
	"fmt"
	"io"
	"mime"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/bundle"
)

// Options is one dev server.
type Options struct {
	Root  string        // the project
	Out   string        // where builds land; empty means <Root>/.aetox-rt/dev
	Rtd   string        // the host the svelte compiler runs in
	Store string        // project whose store holds svelte; empty means Root
	Addr  string        // listen address; empty means 127.0.0.1:0
	Log   io.Writer     // human progress
	Poll  time.Duration // how often the tree is checked; 0 means 700ms
}

// Server is a running dev server.
type Server struct {
	opt   Options
	ln    net.Listener
	srv   *http.Server
	cache *bundle.SvelteCache

	mu      sync.RWMutex
	stamp   time.Time // when the last build finished
	buildMS int64
	err     string

	subsMu sync.Mutex
	subs   map[chan struct{}]bool
}

// Start builds once, serves the output, then rebuilds whenever a source file
// changes. It returns as soon as the first build is on disk.
func Start(opt Options) (*Server, error) {
	// Absolute first: a build joins OutDir to the project root, so a relative
	// pair of them wrote the output under <root>/<root>/... and the server then
	// served a directory that never existed.
	if abs, err := filepath.Abs(opt.Root); err == nil {
		opt.Root = abs
	}
	if opt.Out == "" {
		opt.Out = filepath.Join(opt.Root, ".aetox-rt", "dev")
	} else if !filepath.IsAbs(opt.Out) {
		opt.Out = filepath.Join(opt.Root, opt.Out)
	}
	if opt.Addr == "" {
		opt.Addr = "127.0.0.1:0"
	}
	if opt.Poll <= 0 {
		opt.Poll = 700 * time.Millisecond
	}
	if opt.Log == nil {
		opt.Log = os.Stderr
	}
	s := &Server{opt: opt, cache: bundle.NewSvelteCache(opt.Root, opt.Store, opt.Rtd), subs: map[chan struct{}]bool{}}
	if err := s.build(); err != nil {
		return nil, err
	}
	ln, err := net.Listen("tcp", opt.Addr)
	if err != nil {
		return nil, err
	}
	s.ln = ln
	s.srv = &http.Server{Handler: s}
	go s.srv.Serve(ln)
	go s.watch()
	return s, nil
}

// URL is the address a browser opens.
func (s *Server) URL() string { return "http://" + s.ln.Addr().String() }

// Close stops serving and watching.
func (s *Server) Close() { s.srv.Close() }

func (s *Server) build() error {
	t0 := time.Now()
	_, err := bundle.Build(bundle.Options{
		Root:   s.opt.Root,
		OutDir: s.opt.Out,
		Rtd:    s.opt.Rtd,
		Store:  s.opt.Store,
		Cache:  s.cache,
		Log:    s.opt.Log,
	})
	s.mu.Lock()
	s.buildMS = time.Since(t0).Milliseconds()
	if err != nil {
		s.err = err.Error()
	} else {
		s.err = ""
		s.stamp = time.Now()
	}
	s.mu.Unlock()
	if err != nil {
		fmt.Fprintf(s.opt.Log, "dev: build failed: %v\n", err)
	}
	return err
}

// watch polls the project's mtimes and rebuilds when one moved. Polling rather
// than a watcher because the tree is small and a platform watcher is a
// dependency with its own failure modes; 700 ms is under a person's patience.
func (s *Server) watch() {
	last := TreeStamp(s.opt.Root)
	for range time.Tick(s.opt.Poll) {
		now := TreeStamp(s.opt.Root)
		if now.Equal(last) {
			continue
		}
		last = now
		s.build()
		s.pageChanged()
	}
}

// TreeStamp is the newest mtime under root, skipping what is not source. It is
// the one answer this repo has to "did the tree change": the dev server
// rebuilds when it moves, and `aetox-rt run --watch` restarts on it, so both
// verbs watch a directory the same way instead of growing a second watcher.
func TreeStamp(root string) time.Time {
	var newest time.Time
	_ = filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if d.IsDir() {
			switch d.Name() {
			case "node_modules", "dist", ".git", ".svelte-check":
				return filepath.SkipDir
			}
			if strings.HasPrefix(d.Name(), ".") && p != root {
				return filepath.SkipDir
			}
			return nil
		}
		if info, err := d.Info(); err == nil && info.ModTime().After(newest) {
			newest = info.ModTime()
		}
		return nil
	})
	return newest
}

// pageChanged wakes every open page's reload stream.
func (s *Server) pageChanged() {
	s.subsMu.Lock()
	defer s.subsMu.Unlock()
	for ch := range s.subs {
		select {
		case ch <- struct{}{}:
		default:
		}
	}
}

// ServeHTTP serves the last build, and injects the reload client into HTML so a
// page opened from this server follows the next build.
func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == "/__aetox/reload" {
		s.reload(w, r)
		return
	}
	if r.URL.Path == "/__aetox/status" {
		s.mu.RLock()
		stamp, ms, errText := s.stamp, s.buildMS, s.err
		s.mu.RUnlock()
		fmt.Fprintf(w, "built=%s ms=%d error=%s\n", stamp.Format(time.RFC3339), ms, errText)
		return
	}
	p := filepath.Join(s.opt.Out, filepath.FromSlash(strings.TrimPrefix(r.URL.Path, "/")))
	if r.URL.Path == "/" {
		p = filepath.Join(s.opt.Out, "index.html")
	}
	if !strings.HasPrefix(filepath.Clean(p), filepath.Clean(s.opt.Out)) {
		http.NotFound(w, r)
		return
	}
	b, err := os.ReadFile(p)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	if strings.HasSuffix(p, ".html") {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Write(injectReload(b))
		return
	}
	if ct := mime.TypeByExtension(filepath.Ext(p)); ct != "" {
		w.Header().Set("Content-Type", ct)
	}
	w.Write(b)
}

// reload is the SSE stream each page listens on.
func (s *Server) reload(w http.ResponseWriter, r *http.Request) {
	fl, ok := w.(http.Flusher)
	if !ok {
		http.Error(w, "streaming is not supported here", http.StatusInternalServerError)
		return
	}
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-store")
	ch := make(chan struct{}, 1)
	s.subsMu.Lock()
	s.subs[ch] = true
	s.subsMu.Unlock()
	defer func() {
		s.subsMu.Lock()
		delete(s.subs, ch)
		s.subsMu.Unlock()
	}()
	fmt.Fprint(w, "retry: 500\n\n")
	fl.Flush()
	for {
		select {
		case <-ch:
			fmt.Fprint(w, "data: reload\n\n")
			fl.Flush()
		case <-r.Context().Done():
			return
		}
	}
}

const reloadClient = `<script>new EventSource('/__aetox/reload').onmessage = function () { location.reload() }</script>`

// injectReload puts the client before </body>, or appends it when a page has
// no body — a page that never reloads would look like a build that never ran.
func injectReload(html []byte) []byte {
	s := string(html)
	if i := strings.LastIndex(s, "</body>"); i >= 0 {
		return []byte(s[:i] + reloadClient + s[i:])
	}
	return []byte(s + reloadClient)
}
