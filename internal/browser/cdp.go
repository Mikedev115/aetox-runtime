package browser

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
)

// Browser is one running browser process and the CDP connection to it.
type Browser struct {
	cmd  *exec.Cmd
	conn *Conn
	dir  string

	mu      sync.Mutex
	next    int
	pending map[int]chan cdpReply
	closed  bool
}

type cdpReply struct {
	Result json.RawMessage
	Error  *struct {
		Code    int    `json:"code"`
		Message string `json:"message"`
	}
}

// Find returns the browser binary to drive. AETOX_BROWSER names one outright;
// otherwise Edge is taken from where Windows installs it, then Chrome from the
// PATH. A machine with none of them is told so, never guessed at.
func Find() (string, error) {
	if p := os.Getenv("AETOX_BROWSER"); p != "" {
		if _, err := os.Stat(p); err != nil {
			return "", fmt.Errorf("browser: AETOX_BROWSER=%s: %w", p, err)
		}
		return p, nil
	}
	var candidates []string
	if runtime.GOOS == "windows" {
		for _, root := range []string{os.Getenv("ProgramFiles(x86)"), os.Getenv("ProgramFiles"), os.Getenv("LOCALAPPDATA")} {
			if root == "" {
				continue
			}
			candidates = append(candidates,
				filepath.Join(root, "Microsoft", "Edge", "Application", "msedge.exe"),
				filepath.Join(root, "Google", "Chrome", "Application", "chrome.exe"),
			)
		}
	}
	if runtime.GOOS == "darwin" {
		// An app bundle's binary is not on PATH, so a Mac with Chrome installed
		// finds nothing here unless the bundle is named.
		candidates = append(candidates,
			"/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
			"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
			"/Applications/Chromium.app/Contents/MacOS/Chromium",
		)
	}
	for _, name := range []string{"msedge", "chrome", "chromium", "chromium-browser", "google-chrome"} {
		if p, err := exec.LookPath(name); err == nil {
			candidates = append(candidates, p)
		}
	}
	for _, c := range candidates {
		if st, err := os.Stat(c); err == nil && !st.IsDir() {
			return c, nil
		}
	}
	return "", errors.New("browser: no Edge, Chrome or Chromium found; set AETOX_BROWSER to the binary")
}

// Launch starts the browser headless with a private profile and connects to its
// DevTools endpoint. The URL is read from stderr, which is where Chromium
// prints "DevTools listening on ws://…" once the endpoint is up.
func Launch(bin string) (*Browser, error) {
	dir, err := os.MkdirTemp("", "aetox-rt-browser-")
	if err != nil {
		return nil, err
	}
	args := []string{
		"--headless=new",
		"--disable-gpu",
		// Compositing, the network service and the crash reporter each run in a
		// process of their own by default; measured here, they were 46 + 60 + 19
		// MB of a run that has no window, no page load from the network and
		// nothing to report.
		"--in-process-gpu",
		"--enable-features=NetworkServiceInProcess2",
		"--disable-breakpad",
		"--no-first-run",
		"--no-default-browser-check",
		"--disable-extensions",
		// The browser ships component extensions whose background pages each
		// own a renderer: measured on this machine, ten of them, forty-odd
		// megabytes apiece, before the first test runs. Nothing in a test can
		// reach them, so they are the first thing to go.
		"--disable-component-extensions-with-background-pages",
		"--disable-component-update",
		"--disable-default-apps",
		"--disable-background-networking",
		"--disable-sync",
		"--disable-domain-reliability",
		"--disable-client-side-phishing-detection",
		"--disable-hang-monitor",
		"--disable-ipc-flooding-protection",
		"--disable-popup-blocking",
		"--disable-prompt-on-repost",
		"--disable-dev-shm-usage",
		"--disable-renderer-backgrounding",
		"--disable-background-timer-throttling",
		"--disable-backgrounding-occluded-windows",
		"--metrics-recording-only",
		"--mute-audio",
		"--password-store=basic",
		"--use-mock-keychain",
		// A test page is navigated once per file and never goes back. Keeping
		// the document it left in the back/forward cache holds the whole realm
		// — the test's DOM and its module graph — alive for a navigation that
		// cannot happen.
		"--disable-features=BackForwardCache,AudioServiceOutOfProcess,MediaRouter,OptimizationHints,Translate,CalculateNativeWinOcclusion",
		// One test file does not need a browser's default heap, and the heap a
		// renderer is allowed to grow to is the heap it keeps: measured, a page
		// that ran sixty files held 600 MB of working set on a 50 MB live heap.
		"--js-flags=--max-old-space-size=96 --max-semi-space-size=2",
		"--remote-debugging-port=0",
		"--user-data-dir=" + filepath.Join(dir, "profile"),
		"about:blank",
	}
	// AETOX_BROWSER_ARGS adds flags to the launch without a rebuild, which is
	// how a flag is measured before it is kept: the numbers that decide are
	// taken from the same binary that runs the suite.
	if extra := strings.Fields(os.Getenv("AETOX_BROWSER_ARGS")); len(extra) > 0 {
		args = append(append(args[:len(args)-1:len(args)-1], extra...), args[len(args)-1])
	}
	cmd := exec.Command(bin, args...)
	stderr, err := cmd.StderrPipe()
	if err != nil {
		os.RemoveAll(dir)
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		os.RemoveAll(dir)
		return nil, fmt.Errorf("browser: start %s: %w", bin, err)
	}
	b := &Browser{cmd: cmd, dir: dir, pending: map[int]chan cdpReply{}}

	wsURL := ""
	sc := bufio.NewScanner(stderr)
	sc.Buffer(make([]byte, 0, 64<<10), 1<<20)
	deadline := time.Now().Add(20 * time.Second)
	for sc.Scan() {
		line := sc.Text()
		if i := strings.Index(line, "ws://"); i >= 0 {
			wsURL = strings.TrimSpace(line[i:])
			break
		}
		if time.Now().After(deadline) {
			break
		}
	}
	// stderr keeps being drained: a browser that fills its pipe blocks.
	go func() {
		for sc.Scan() {
		}
	}()
	if wsURL == "" {
		b.Kill()
		return nil, errors.New("browser: the DevTools endpoint never announced itself")
	}
	conn, err := Dial(wsURL)
	if err != nil {
		b.Kill()
		return nil, err
	}
	b.conn = conn
	go b.readLoop()
	return b, nil
}

func (b *Browser) readLoop() {
	for {
		msg, err := b.conn.ReadText()
		if err != nil {
			b.mu.Lock()
			b.closed = true
			for id, ch := range b.pending {
				close(ch)
				delete(b.pending, id)
			}
			b.mu.Unlock()
			return
		}
		var head struct {
			ID     int             `json:"id"`
			Result json.RawMessage `json:"result"`
			Error  *struct {
				Code    int    `json:"code"`
				Message string `json:"message"`
			} `json:"error"`
		}
		if json.Unmarshal(msg, &head) != nil || head.ID == 0 {
			// An event, not a reply: nothing here waits on one. AETOX_CDP_EVENTS
			// prints them, which is the only way to see why a page's own module
			// fetch failed — the driver's answer says it failed, never what the
			// browser said about it.
			if os.Getenv("AETOX_CDP_EVENTS") != "" && len(msg) > 0 {
				if len(msg) > 400 {
					msg = msg[:400]
				}
				fmt.Fprintf(os.Stderr, "cdp-event %s\n", msg)
			}
			continue
		}
		b.mu.Lock()
		ch := b.pending[head.ID]
		delete(b.pending, head.ID)
		b.mu.Unlock()
		if ch != nil {
			ch <- cdpReply{Result: head.Result, Error: head.Error}
		}
	}
}

// Call sends one CDP command and waits for its reply. sessionID empty talks to
// the browser; a page command carries the session the target was attached with.
func (b *Browser) Call(sessionID, method string, params any, out any) error {
	b.mu.Lock()
	if b.closed {
		b.mu.Unlock()
		return errors.New("browser: the connection is closed")
	}
	b.next++
	id := b.next
	ch := make(chan cdpReply, 1)
	b.pending[id] = ch
	b.mu.Unlock()

	body := map[string]any{"id": id, "method": method}
	if params != nil {
		body["params"] = params
	}
	if sessionID != "" {
		body["sessionId"] = sessionID
	}
	raw, err := json.Marshal(body)
	if err != nil {
		return err
	}
	if err := b.conn.WriteText(raw); err != nil {
		return fmt.Errorf("browser: %s: %w", method, err)
	}
	select {
	case reply, ok := <-ch:
		if !ok {
			return fmt.Errorf("browser: %s: the connection ended", method)
		}
		if reply.Error != nil {
			return fmt.Errorf("browser: %s: %s", method, reply.Error.Message)
		}
		if out != nil && len(reply.Result) > 0 {
			return json.Unmarshal(reply.Result, out)
		}
		return nil
	case <-time.After(60 * time.Second):
		return fmt.Errorf("browser: %s: no reply in 60s", method)
	}
}

// NewPage opens a tab and returns the session that talks to it.
// NewPageInContext opens a tab inside a browser context of its own. A context
// is what a separate profile would have been: its own cookies, localStorage and
// IndexedDB. Pages in one context share those — cookies ignore the port — and a
// suite that writes storage in one file then saw it in another. The context id
// comes back so the caller can dispose of it.
func (b *Browser) NewPageInContext() (session, contextID, targetID string, err error) {
	var ctx struct {
		BrowserContextID string `json:"browserContextId"`
	}
	if cerr := b.Call("", "Target.createBrowserContext", nil, &ctx); cerr != nil || ctx.BrowserContextID == "" {
		// An older browser without contexts still gets a page; the caller decides
		// whether isolation matters more than the speed.
		s, t, nerr := b.NewTargetInContext("")
		return s, "", t, nerr
	}
	s, t, err := b.NewTargetInContext(ctx.BrowserContextID)
	return s, ctx.BrowserContextID, t, err
}

// NewTargetInContext opens a tab in ctx (the default context when ctx is empty)
// and returns the session that talks to it and the tab's own id, which is what
// closes it again.
func (b *Browser) NewTargetInContext(ctx string) (session, targetID string, err error) {
	params := map[string]any{"url": "about:blank"}
	if ctx != "" {
		params["browserContextId"] = ctx
	}
	var created struct {
		TargetID string `json:"targetId"`
	}
	if err := b.Call("", "Target.createTarget", params, &created); err != nil {
		return "", "", err
	}
	var attached struct {
		SessionID string `json:"sessionId"`
	}
	if err := b.Call("", "Target.attachToTarget", map[string]any{"targetId": created.TargetID, "flatten": true}, &attached); err != nil {
		return "", "", err
	}
	if attached.SessionID == "" {
		return "", "", errors.New("browser: the tab was created but not attached")
	}
	if err := b.Call(attached.SessionID, "Page.enable", nil, nil); err != nil {
		return "", "", err
	}
	if os.Getenv("AETOX_CDP_EVENTS") != "" {
		for _, domain := range []string{"Runtime.enable", "Log.enable", "Network.enable"} {
			b.Call(attached.SessionID, domain, nil, nil)
		}
	}
	return attached.SessionID, created.TargetID, nil
}

func (b *Browser) NewPage() (session string, err error) {
	session, _, err = b.NewTargetInContext("")
	return session, err
}

// Navigate loads url in the session's tab and waits until the document reports
// itself complete. Waiting on readyState rather than the load event keeps the
// event plumbing out of the client, and covers a page whose scripts are modules.
func (b *Browser) Navigate(session, url string) error {
	if err := b.Call(session, "Page.navigate", map[string]any{"url": url}, nil); err != nil {
		return err
	}
	deadline := time.Now().Add(30 * time.Second)
	for time.Now().Before(deadline) {
		var res struct {
			Result struct {
				Value string `json:"value"`
			} `json:"result"`
		}
		if err := b.Call(session, "Runtime.evaluate", map[string]any{
			"expression":    "document.readyState",
			"returnByValue": true,
		}, &res); err != nil {
			return err
		}
		if res.Result.Value == "complete" {
			return nil
		}
		time.Sleep(50 * time.Millisecond)
	}
	return fmt.Errorf("browser: %s did not finish loading in 30s", url)
}

// Evaluate runs expression in the page and decodes the value into out. A
// promise is awaited, which is how the driver hands its result back.
func (b *Browser) Evaluate(session, expression string, out any) error {
	var res struct {
		Result struct {
			Value json.RawMessage `json:"value"`
			Type  string          `json:"type"`
		} `json:"result"`
		ExceptionDetails *struct {
			Text      string `json:"text"`
			Exception *struct {
				Description string `json:"description"`
			} `json:"exception"`
		} `json:"exceptionDetails"`
	}
	if err := b.Call(session, "Runtime.evaluate", map[string]any{
		"expression":    expression,
		"awaitPromise":  true,
		"returnByValue": true,
	}, &res); err != nil {
		return err
	}
	if res.ExceptionDetails != nil {
		detail := res.ExceptionDetails.Text
		if res.ExceptionDetails.Exception != nil && res.ExceptionDetails.Exception.Description != "" {
			detail = res.ExceptionDetails.Exception.Description
		}
		return fmt.Errorf("browser: the page threw: %s", firstLine(detail))
	}
	if out == nil {
		return nil
	}
	if len(res.Result.Value) == 0 || bytes.Equal(res.Result.Value, []byte("null")) {
		return errors.New("browser: the page answered with no value")
	}
	return json.Unmarshal(res.Result.Value, out)
}

func firstLine(s string) string {
	if i := strings.IndexByte(s, '\n'); i >= 0 {
		return s[:i]
	}
	return s
}

// Kill ends the browser and removes its private profile. Both are safe to call
// twice: a launch that failed still owns a directory.
func (b *Browser) Kill() {
	if b.conn != nil {
		b.conn.Close()
	}
	if b.cmd != nil && b.cmd.Process != nil {
		_ = b.cmd.Process.Kill()
		_, _ = b.cmd.Process.Wait()
	}
	if b.dir != "" {
		os.RemoveAll(b.dir)
	}
}
