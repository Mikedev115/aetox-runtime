// Package pkg installs a project's npm dependencies the way `npm ci` does,
// without npm: read packuments from a registry, resolve semver ranges the way
// npm's resolver does, record the result in a lockfile, and link node_modules
// out of a shared content store.
//
// A project's workspaces and `file:` directories are linked into node_modules
// rather than copied, their dependencies resolved into the same tree, and the
// lifecycle scripts the packages ask for run once the tree is in place. `git:`
// and `http:` specs and `npm:` aliases are still refused with a message naming
// them rather than guessed at.
package pkg

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/pkg/httpx"
	"github.com/aetox/aetox-runtime/internal/pkg/report"
)

const (
	// DefaultRegistry is the registry a project installs from unless
	// AETOX_NPM_REGISTRY names another.
	DefaultRegistry = "https://registry.npmjs.org"

	// packumentAccept asks for npm's abbreviated install document. It carries
	// exactly what an install reads — versions, dependencies, peer metadata,
	// dist, platform fields — and is a fraction of the full metadata, which is
	// what makes one request per package affordable.
	packumentAccept = "application/vnd.npm.install-v1+json"

	userAgent = "aetox-rt/0.2.0"

	// maxPackument caps one metadata response so a registry cannot fill the
	// disk or the heap. The largest install documents published are a few MB.
	maxPackument = 128 << 20

	// retryAttempts and retryBase shape the retry of a request that failed in a
	// way that may pass later: a dropped connection, a 429, a 5xx.
	retryAttempts = 4
	retryBase     = 250 * time.Millisecond
	maxRetryWait  = 30 * time.Second
)

// nameRE is the shape of an npm package name, the same rule npmfetch applies:
// no "..", no scheme, nothing a registry URL or a cache file name could be
// steered with.
var nameRE = regexp.MustCompile(`^(@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$`)

// Dist is where a version's tarball lives and what it must hash to.
type Dist struct {
	Tarball   string `json:"tarball"`
	Integrity string `json:"integrity,omitempty"`
	Shasum    string `json:"shasum,omitempty"`
}

// Version is one version document of a packument.
type Version struct {
	Version              string              `json:"version"`
	Dependencies         map[string]string   `json:"dependencies,omitempty"`
	OptionalDependencies map[string]string   `json:"optionalDependencies,omitempty"`
	PeerDependencies     map[string]string   `json:"peerDependencies,omitempty"`
	PeerDependenciesMeta map[string]PeerMeta `json:"peerDependenciesMeta,omitempty"`
	Bin                  json.RawMessage     `json:"bin,omitempty"`
	Dist                 json.RawMessage     `json:"dist"`
	Engines              map[string]string   `json:"engines,omitempty"`
	OS                   []string            `json:"os,omitempty"`
	CPU                  []string            `json:"cpu,omitempty"`
	Libc                 []string            `json:"libc,omitempty"`
	Deprecated           string              `json:"deprecated,omitempty"`
}

// PeerMeta is one entry of peerDependenciesMeta.
type PeerMeta struct {
	Optional bool `json:"optional,omitempty"`
}

// Dist decodes the version's dist object.
func (v *Version) Info() (Dist, error) {
	var d Dist
	if len(v.Dist) == 0 {
		return d, errors.New("no dist")
	}
	err := json.Unmarshal(v.Dist, &d)
	return d, err
}

// Packument is what a registry says about one package name.
type Packument struct {
	Name     string             `json:"name"`
	DistTags map[string]string  `json:"dist-tags,omitempty"`
	Versions map[string]Version `json:"versions"`
	// Skipped counts the versions whose records did not decode; they are not
	// candidates, and a caller that cares can say how many there were.
	Skipped int `json:"-"`
}

// NotFoundError is a package the registry does not have. It is never retried:
// a 404 is the answer, not a hiccup.
type NotFoundError struct{ Name string }

func (e *NotFoundError) Error() string { return e.Name + ": not found in the registry" }

// RegistryError is any other answer the registry gave that is not a document.
type RegistryError struct {
	URL    string
	Status int
	Detail string
}

func (e *RegistryError) Error() string {
	if e.Detail == "" {
		return fmt.Sprintf("GET %s: HTTP %d", e.URL, e.Status)
	}
	return fmt.Sprintf("GET %s: HTTP %d: %s", e.URL, e.Status, e.Detail)
}

// Client reads packuments from a registry and keeps them in a cache directory
// under the store, so a second install of the same project asks for nothing it
// already has and a changed document is noticed by ETag rather than refetched.
type Client struct {
	URL      string
	CacheDir string
	HTTP     *http.Client
	Now      func() time.Time
	// TTL is how long a cached packument is trusted without asking the
	// registry whether it changed. npm uses the response's cache-control;
	// a fixed window is enough for a resolver that has a lockfile behind it.
	TTL     time.Duration
	Refresh bool
	Sleep   func(time.Duration)

	// Requests counts registry round-trips, Revalidated the 304s among them,
	// Hits the answers that never left the cache.
	Requests    int
	Revalidated int
	Hits        int

	// mu guards packs, inflight and the three counters, because a prefetch
	// reads and writes them on pool goroutines while the resolver does the
	// same on its own.
	mu       sync.Mutex
	packs    map[string]*Packument
	inflight map[string]*call

	// pool carries prefetch jobs. It is started on first use and drained by
	// Wait, so a run leaves no goroutine behind and its counters are final
	// before anyone reads them.
	pool     chan string
	poolOnce sync.Once
	poolWG   sync.WaitGroup
	closed   bool
}

// call is one packument request in flight: whoever wants the same document
// while it is on the wire waits for this rather than asking again.
type call struct {
	done chan struct{}
	p    *Packument
	err  error
}

// prefetchWorkers bounds how many packuments a prefetch keeps in flight. Deno
// fans out over every pending node at once (denoland/deno #32416); a fixed pool
// keeps the registry from being asked for a hundred documents at the same
// instant while still hiding the round trip behind the resolver's own work.
const prefetchWorkers = 32

// NewClient returns a client reading from registry and caching under
// storeRoot/registry. An empty registry means AETOX_NPM_REGISTRY, else npm's
// public registry.
func NewClient(storeRoot, registry string) *Client {
	if registry == "" {
		registry = os.Getenv("AETOX_NPM_REGISTRY")
	}
	if registry == "" {
		registry = DefaultRegistry
	}
	return &Client{
		URL:      strings.TrimSuffix(registry, "/"),
		CacheDir: filepath.Join(storeRoot, "registry"),
		HTTP:     &http.Client{Timeout: 120 * time.Second, Transport: httpx.Transport()},
		Now:      time.Now,
		TTL:      5 * time.Minute,
		Sleep:    time.Sleep,
		packs:    map[string]*Packument{},
		inflight: map[string]*call{},
	}
}

// cacheEntry is one file in the packument cache: the document as the registry
// sent it, plus what is needed to ask whether it still holds.
type cacheEntry struct {
	URL     string          `json:"url"`
	ETag    string          `json:"etag,omitempty"`
	Fetched time.Time       `json:"fetched"`
	Body    json.RawMessage `json:"packument"`
}

// Packument returns one package's metadata, from the cache when it is fresh
// enough and by revalidating it when it is not.
func (c *Client) Packument(name string) (*Packument, error) {
	c.mu.Lock()
	if p, ok := c.packs[name]; ok {
		c.mu.Unlock()
		return p, nil
	}
	if in, ok := c.inflight[name]; ok {
		c.mu.Unlock()
		<-in.done
		return in.p, in.err
	}
	in := &call{done: make(chan struct{})}
	c.inflight[name] = in
	c.mu.Unlock()

	p, err := c.packument(name)

	c.mu.Lock()
	delete(c.inflight, name)
	if err == nil {
		c.packs[name] = p
	}
	in.p, in.err = p, err
	c.mu.Unlock()
	close(in.done)
	if err != nil {
		return nil, err
	}
	return p, nil
}

// Prefetch asks for these package names ahead of the edge that will need them.
//
// The resolver is a walk: it picks one edge at a time, and each pick that is
// not already cached costs a registry round trip, so a cold install sits idle
// for the length of one round trip per package. A version that has just been
// picked names its own dependencies, and those are exactly the edges the walk
// is about to reach, so asking for them now lets the answer arrive while the
// walk is still opening the previous packages (denoland/deno #32416 does the
// same fan-out in Deno's resolver).
//
// This only ever warms: a name already answered or already asked for is
// skipped, a failure is not remembered, and nothing here decides a version. The
// walk still runs edge by edge and still reads its answers from Packument, so
// the tree and the lockfile it produces do not depend on prefetching at all.
func (c *Client) Prefetch(names []string) {
	for _, name := range names {
		if !nameRE.MatchString(name) {
			continue // not a package name: the walk will refuse it by name
		}
		c.mu.Lock()
		_, have := c.packs[name]
		_, asking := c.inflight[name]
		closed := c.closed
		c.mu.Unlock()
		if have || asking || closed {
			continue
		}
		c.startPool()
		c.poolWG.Add(1)
		select {
		case c.pool <- name:
		default:
			// The pool is full: this edge is left to the walk, which will ask
			// for it in its turn and wait for it then. Dropping work is the
			// right failure here — a prefetch that blocks resolution has
			// stopped being a prefetch.
			c.poolWG.Done()
		}
	}
}

func (c *Client) startPool() {
	c.poolOnce.Do(func() {
		c.pool = make(chan string, prefetchWorkers)
		for i := 0; i < prefetchWorkers; i++ {
			go func() {
				for name := range c.pool {
					_, _ = c.Packument(name) // a failure is the walk's to report
					c.poolWG.Done()
				}
			}()
		}
	})
}

// Wait drains the prefetch pool, so the counters are final and no goroutine
// outlives the resolution that started it.
func (c *Client) Wait() {
	c.poolWG.Wait()
	c.mu.Lock()
	closed := c.closed
	c.closed = true
	c.mu.Unlock()
	if p := c.pool; p != nil && !closed {
		close(p)
	}
}

func (c *Client) packument(name string) (*Packument, error) {
	if !nameRE.MatchString(name) {
		return nil, fmt.Errorf("%q is not an npm package name", name)
	}
	cachePath := filepath.Join(c.CacheDir, url.QueryEscape(name)+".json")
	entry := readCache(cachePath)
	if entry != nil && !c.Refresh && c.Now().Sub(entry.Fetched) < c.TTL {
		p, err := parsePackument(name, entry.Body)
		if err == nil {
			c.mu.Lock()
			c.Hits++
			c.mu.Unlock()
			return p, nil
		}
		entry = nil // a corrupt cache file is refetched, not reported
	}
	etag := ""
	if entry != nil {
		etag = entry.ETag
	}
	reqURL := c.URL + "/" + name
	body, newETag, err := c.get(reqURL, etag, name)
	if err != nil {
		return nil, err
	}
	if body == nil { // 304: the cached document is current
		c.mu.Lock()
		c.Revalidated++
		c.mu.Unlock()
		entry.Fetched = c.Now()
		writeCache(cachePath, entry)
		return parsePackument(name, entry.Body)
	}
	p, err := parsePackument(name, body)
	if err != nil {
		return nil, fmt.Errorf("%s: %v", reqURL, err)
	}
	writeCache(cachePath, &cacheEntry{URL: reqURL, ETag: newETag, Fetched: c.Now(), Body: body})
	return p, nil
}

// get fetches one document. A nil body means the registry answered 304 Not
// Modified, which is the cached copy's answer and not an error.
func (c *Client) get(reqURL, etag, name string) ([]byte, string, error) {
	var lastErr error
	var wait time.Duration
	for attempt := 0; attempt < retryAttempts; attempt++ {
		if attempt > 0 {
			d := wait
			if d <= 0 {
				d = retryWait(attempt)
			}
			wait = 0
			c.Sleep(d)
		}
		req, err := http.NewRequest(http.MethodGet, reqURL, nil)
		if err != nil {
			return nil, "", err
		}
		req.Header.Set("Accept", packumentAccept)
		req.Header.Set("User-Agent", userAgent)
		if etag != "" {
			req.Header.Set("If-None-Match", etag)
		}
		c.mu.Lock()
		c.Requests++
		c.mu.Unlock()
		resp, err := c.HTTP.Do(req)
		if err != nil {
			lastErr = fmt.Errorf("GET %s: %v", reqURL, err)
			continue
		}
		switch {
		case resp.StatusCode == http.StatusNotModified:
			drain(resp)
			return nil, "", nil
		case resp.StatusCode == http.StatusOK:
			b, rerr := io.ReadAll(io.LimitReader(resp.Body, maxPackument+1))
			etag := resp.Header.Get("ETag")
			drain(resp)
			if rerr != nil {
				lastErr = fmt.Errorf("GET %s: %v", reqURL, rerr)
				continue
			}
			if len(b) > maxPackument {
				return nil, "", fmt.Errorf("GET %s: larger than %d MB", reqURL, maxPackument>>20)
			}
			report.AddPackument(len(b))
			report.SetProtocol(resp.Proto)
			return b, etag, nil
		case resp.StatusCode == http.StatusNotFound:
			drain(resp)
			return nil, "", &NotFoundError{Name: name}
		case resp.StatusCode == http.StatusTooManyRequests || resp.StatusCode >= 500:
			// The registry named its own wait, or the backoff is used.
			wait = retryAfter(resp.Header.Get("Retry-After"))
			lastErr = &RegistryError{URL: reqURL, Status: resp.StatusCode, Detail: snippet(resp)}
			drain(resp)
			continue
		default:
			e := &RegistryError{URL: reqURL, Status: resp.StatusCode, Detail: snippet(resp)}
			drain(resp)
			return nil, "", e
		}
	}
	return nil, "", lastErr
}

// retryWait is the pause before attempt n (1 is the pause after the first
// failure), doubled each time from retryBase and capped.
func retryWait(attempt int) time.Duration {
	d := retryBase << (attempt - 1)
	if d > 8*time.Second {
		d = 8 * time.Second
	}
	return d
}

func retryAfter(v string) time.Duration {
	if v == "" {
		return 0
	}
	secs, err := strconv.Atoi(strings.TrimSpace(v))
	if err != nil || secs <= 0 {
		return 0
	}
	d := time.Duration(secs) * time.Second
	if d > maxRetryWait {
		d = maxRetryWait
	}
	return d
}

// snippet keeps a small part of an error response for the message.
func snippet(resp *http.Response) string {
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 512))
	return strings.TrimSpace(strings.ReplaceAll(string(b), "\n", " "))
}

func drain(resp *http.Response) {
	io.Copy(io.Discard, io.LimitReader(resp.Body, 1<<20))
	resp.Body.Close()
}

// parsePackument decodes one registry document. A version whose own record does
// not decode is left out rather than failing the package: the registry still
// serves documents from 2011 whose engines, dependencies or bin fields have
// types that no installer accepts today (jsdom 0.0.1 among them), and one such
// record must not hide the hundred versions beside it. npm reads these as plain
// JS objects, which is why it never noticed; a Go struct has to say so.
func parsePackument(name string, body []byte) (*Packument, error) {
	var doc struct {
		Name     string                     `json:"name"`
		DistTags map[string]string          `json:"dist-tags"`
		Versions map[string]json.RawMessage `json:"versions"`
	}
	if err := json.Unmarshal(body, &doc); err != nil {
		return nil, fmt.Errorf("%s: registry document is not JSON: %v", name, err)
	}
	p := &Packument{Name: doc.Name, DistTags: doc.DistTags, Versions: map[string]Version{}}
	var skipped int
	for version, raw := range doc.Versions {
		var one Version
		if err := json.Unmarshal(raw, &one); err != nil {
			skipped++
			continue
		}
		if one.Version == "" {
			one.Version = version
		}
		p.Versions[version] = one
	}
	if len(p.Versions) == 0 {
		return nil, fmt.Errorf("%s: registry document lists no readable versions", name)
	}
	if p.Name == "" {
		p.Name = name
	}
	p.Skipped = skipped
	return p, nil
}

func readCache(p string) *cacheEntry {
	b, err := os.ReadFile(p)
	if err != nil {
		return nil
	}
	var e cacheEntry
	if err := json.Unmarshal(b, &e); err != nil || len(e.Body) == 0 {
		return nil
	}
	return &e
}

func writeCache(p string, e *cacheEntry) {
	if e == nil {
		return
	}
	b, err := json.Marshal(e)
	if err != nil {
		return
	}
	if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
		return
	}
	// The cache is an optimisation: a file that cannot be written costs
	// requests next run, not correctness, so the error is not carried up.
	_ = writeFileAtomic(p, b, 0o644)
}

// writeFileAtomic writes p through a temp file in its own directory, so a
// reader never sees half a document.
func writeFileAtomic(p string, b []byte, mode os.FileMode) error {
	f, err := os.CreateTemp(filepath.Dir(p), "."+filepath.Base(p)+".*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	if _, err := f.Write(b); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Chmod(mode); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Close(); err != nil {
		os.Remove(tmp)
		return err
	}
	if err := os.Rename(tmp, p); err != nil {
		os.Remove(tmp)
		return err
	}
	return nil
}
