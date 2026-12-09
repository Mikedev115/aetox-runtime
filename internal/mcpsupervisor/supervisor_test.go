package mcpsupervisor

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// TestSupervisorKillsAndRestarts is the step-5 check: three servers, one of
// them a hog, and the other two must keep answering while the hog is killed
// for RSS and restarted. It prints the numbers the report quotes.
func TestSupervisorKillsAndRestarts(t *testing.T) {
	node, err := exec.LookPath("node")
	if err != nil {
		t.Skip("node is not on PATH")
	}
	fixture, err := filepath.Abs("testdata/server.mjs")
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	cfgPath := filepath.Join(dir, "aetox-mcp.json")
	cfg := fmt.Sprintf(`{"servers":{
  "a":   {"command":%q,"args":[%q,"alpha","echo"],"limits":{"rss_mb":80,"timeout_ms":15000},"restart":{"max":3,"backoff_ms":50}},
  "b":   {"command":%q,"args":[%q,"beta","echo"], "limits":{"rss_mb":80,"timeout_ms":15000},"restart":{"max":3,"backoff_ms":50}},
  "hog": {"command":%q,"args":[%q,"hog","hog"],   "limits":{"rss_mb":80,"timeout_ms":15000},"restart":{"max":3,"backoff_ms":50}}
}}`, node, fixture, node, fixture, node, fixture)
	if err := os.WriteFile(cfgPath, []byte(cfg), 0o644); err != nil {
		t.Fatal(err)
	}
	conf, err := Load(cfgPath)
	if err != nil {
		t.Fatal(err)
	}

	var log strings.Builder
	sup := New(conf, "", &log)

	inR, inW := io.Pipe()
	outR, outW := io.Pipe()
	done := make(chan struct{})
	go func() {
		sup.Run(inR, outW)
		outW.Close()
		close(done)
	}()

	c := newTestClient(t, outR, inW)

	if _, err := c.call("initialize", map[string]any{}); err != nil {
		t.Fatal(err)
	}
	c.notify("notifications/initialized")

	var listed struct {
		Tools []struct {
			Name string `json:"name"`
		} `json:"tools"`
	}
	if err := c.callInto("tools/list", map[string]any{}, &listed); err != nil {
		t.Fatal(err)
	}
	names := map[string]bool{}
	for _, tl := range listed.Tools {
		names[tl.Name] = true
	}
	for _, want := range []string{"a__echo", "b__echo", "hog__hog"} {
		if !names[want] {
			t.Fatalf("tools/list lacks %s: %v", want, names)
		}
	}

	if got := c.callText(t, "a__echo", map[string]any{"text": "alpha-ok"}); got != "alpha-ok" {
		t.Fatalf("a__echo answered %q", got)
	}

	// The hog never answers; the supervisor's sampler must kill it and report
	// mcp.server.rss, then restart it.
	start := time.Now()
	res := c.callRaw("hog__hog", map[string]any{})
	killMS := time.Since(start).Milliseconds()
	if res == nil {
		t.Fatal("hog call got no result")
	}
	var payload struct {
		Code    string `json:"code"`
		Message string `json:"message"`
	}
	text := firstText(res)
	if err := json.Unmarshal([]byte(text), &payload); err != nil {
		t.Fatalf("hog answer is not the code object: %q", text)
	}
	if payload.Code != "mcp.server.rss" {
		t.Fatalf("hog code = %q, want mcp.server.rss (%s)", payload.Code, payload.Message)
	}

	// The other server is untouched by the kill.
	if got := c.callText(t, "b__echo", map[string]any{"text": "beta-ok"}); got != "beta-ok" {
		t.Fatalf("b__echo answered %q after the hog kill", got)
	}
	// The hog server came back: its echo tool answers again.
	deadline := time.Now().Add(10 * time.Second)
	for {
		r := c.callRaw("hog__echo", map[string]any{"text": "hog-back"})
		if r != nil && !isError(r) && firstText(r) == "hog-back" {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("hog server did not come back after its restart: %+v", r)
		}
		time.Sleep(50 * time.Millisecond)
	}

	inW.Close()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		t.Fatal("supervisor did not stop")
	}

	summary := ""
	for _, line := range strings.Split(log.String(), "\n") {
		if strings.HasPrefix(line, "supervisor: servers=") {
			summary = line
		}
	}
	if summary == "" {
		t.Fatalf("no summary line in:\n%s", log.String())
	}
	vals := map[string]string{}
	for _, f := range strings.Fields(summary) {
		if k, v, ok := strings.Cut(f, "="); ok {
			vals[k] = v
		}
	}
	num := func(k string) int {
		var n int
		if _, err := fmt.Sscanf(vals[k], "%d", &n); err != nil {
			t.Fatalf("summary %q: %s is not a number", summary, k)
		}
		return n
	}
	total := num("total_peak_mb")
	servers, tools, kills, restarts, failed := num("servers"), num("tools"), num("kills"), num("restarts"), num("failed")
	if servers != 3 || tools != 4 || kills != 1 || restarts < 1 || failed != 0 {
		t.Fatalf("summary unexpected: %s", summary)
	}
	if total > 300 {
		t.Fatalf("supervisor's servers spent %d MB, over the 300 MB ceiling: %s", total, summary)
	}
	t.Logf("kill %d ms; %s", killMS, summary)
}

// --- a raw JSON-RPC client over the pipes ---------------------------------

type testClient struct {
	t   *testing.T
	in  *bufio.Reader
	out io.Writer
	id  int
}

func newTestClient(t *testing.T, r io.Reader, w io.Writer) *testClient {
	return &testClient{t: t, in: bufio.NewReaderSize(r, 64*1024), out: w}
}

func (c *testClient) send(v any) {
	b, err := json.Marshal(v)
	if err != nil {
		c.t.Fatal(err)
	}
	if _, err := c.out.Write(append(b, '\n')); err != nil {
		c.t.Fatal(err)
	}
}

func (c *testClient) notify(method string) {
	c.send(map[string]any{"jsonrpc": "2.0", "method": method})
}

// call sends a request and returns the raw result.
func (c *testClient) call(method string, params any) (json.RawMessage, error) {
	c.id++
	id := c.id
	c.send(map[string]any{"jsonrpc": "2.0", "id": id, "method": method, "params": params})
	for {
		line, err := c.in.ReadBytes('\n')
		if err != nil {
			return nil, err
		}
		var m struct {
			ID     *int            `json:"id"`
			Result json.RawMessage `json:"result"`
			Error  *rpcError       `json:"error"`
		}
		if json.Unmarshal(line, &m) != nil || m.ID == nil || *m.ID != id {
			continue
		}
		if m.Error != nil {
			return nil, fmt.Errorf("%s: %s", method, m.Error.Message)
		}
		return m.Result, nil
	}
}

func (c *testClient) callInto(method string, params, out any) error {
	r, err := c.call(method, params)
	if err != nil {
		return err
	}
	return json.Unmarshal(r, out)
}

// callRaw is call without a t.Fatal: a tool that fails on purpose returns a
// result, not an error.
func (c *testClient) callRaw(tool string, args map[string]any) map[string]any {
	r, err := c.call("tools/call", map[string]any{"name": tool, "arguments": args})
	if err != nil {
		return nil
	}
	var out map[string]any
	if json.Unmarshal(r, &out) != nil {
		return nil
	}
	return out
}

func (c *testClient) callText(t *testing.T, tool string, args map[string]any) string {
	r := c.callRaw(tool, args)
	if r == nil {
		t.Fatalf("%s: no result", tool)
	}
	if isError(r) {
		t.Fatalf("%s: isError: %s", tool, firstText(r))
	}
	return firstText(r)
}

func isError(r map[string]any) bool {
	v, _ := r["isError"].(bool)
	return v
}

func firstText(r map[string]any) string {
	content, _ := r["content"].([]any)
	if len(content) == 0 {
		return ""
	}
	first, _ := content[0].(map[string]any)
	s, _ := first["text"].(string)
	return s
}
