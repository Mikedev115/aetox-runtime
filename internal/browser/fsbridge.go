package browser

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
)

// fsJS is node:fs inside a page. It is synchronous on purpose: a test calls
// readFileSync and expects the bytes on the next line, and the page has no way
// to give them asynchronously without changing the test. The work is done by the
// runner over loopback, restricted to the project root.
const fsJS = `function call(op, args) {
  const xhr = new XMLHttpRequest()
  xhr.open('POST', '/__fs', false)
  xhr.setRequestHeader('content-type', 'application/json')
  xhr.send(JSON.stringify({ op: op, args: args }))
  let res
  try { res = JSON.parse(xhr.responseText || '{}') } catch (e) { throw new Error('aetox fs bridge: ' + xhr.status) }
  if (res.error) throw new Error(res.error)
  return res.value
}
function bytes(v) { return Uint8Array.from(v) }
export function readFileSync(p, enc) {
  const v = call('readFileSync', [String(p), typeof enc === 'string' ? enc : null])
  return typeof enc === 'string' ? v : bytes(v)
}
export function existsSync(p) { return call('existsSync', [String(p)]) }
// readdirSync answers bare names unless the caller asked for withFileTypes,
// as vitest does: entry.isDirectory is not a function came from this
// returning strings where node returns a Dirent.
export function readdirSync(p, opts) {
  const types = !!(opts && opts.withFileTypes)
  const v = call('readdirSync', [String(p), types])
  if (!types) return v
  return v.map((e) => ({ name: e.name, isDirectory: () => e.dir, isFile: () => !e.dir }))
}
export function writeFileSync(p, data) { return call('writeFileSync', [String(p), String(data)]) }
export function mkdirSync(p) { return call('mkdirSync', [String(p)]) }
export function rmSync(p) { return call('rmSync', [String(p)]) }
export function statSync(p) {
  const s = call('statSync', [String(p)])
  return { size: s.size, mtimeMs: s.mtimeMs, isDirectory: () => s.dir, isFile: () => !s.dir }
}
const fs = { readFileSync, existsSync, readdirSync, writeFileSync, mkdirSync, rmSync, statSync }
export default fs
`

// pathJS is node:path inside a page: pure string work, so it needs no bridge.
const pathJS = `export const sep = '/'
export const delimiter = ':'
export function normalize(p) {
  const abs = p.startsWith('/')
  const out = []
  for (const part of String(p).split('/')) {
    if (part === '' || part === '.') continue
    if (part === '..') { if (out.length && out[out.length - 1] !== '..') out.pop(); else if (!abs) out.push('..'); continue }
    out.push(part)
  }
  return (abs ? '/' : '') + out.join('/') || (abs ? '/' : '.')
}
export function join(...parts) { return normalize(parts.filter((p) => p !== '').join('/')) }
export function dirname(p) { const s = String(p).replace(/\/+$/, ''); const i = s.lastIndexOf('/'); return i <= 0 ? (s.startsWith('/') ? '/' : '.') : s.slice(0, i) }
export function basename(p, ext) { const s = String(p).replace(/\/+$/, ''); const b = s.slice(s.lastIndexOf('/') + 1); return ext && b.endsWith(ext) ? b.slice(0, -ext.length) : b }
export function extname(p) { const b = basename(p); const i = b.lastIndexOf('.'); return i <= 0 ? '' : b.slice(i) }
export function isAbsolute(p) { return String(p).startsWith('/') || /^[A-Za-z]:[\\/]/.test(String(p)) }
export function resolve(...parts) { let out = ''; for (const p of parts) { out = isAbsolute(p) ? String(p) : out + '/' + String(p) } return normalize(out) }
export function relative(a, b) { return String(b).startsWith(String(a)) ? String(b).slice(String(a).length).replace(/^\//, '') : String(b) }
const path = { sep, delimiter, normalize, join, dirname, basename, extname, isAbsolute, resolve, relative }
export default path
`

// fsHandler answers one node:fs call from the page. Every path is resolved
// against the project root and refused when it lands outside: the page runs the
// project's own tests, and a test does not reach the rest of the disk.
func (p *Page) fsHandler(w http.ResponseWriter, r *http.Request) {
	var req struct {
		Op   string            `json:"op"`
		Args []json.RawMessage `json:"args"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, map[string]any{"error": err.Error()})
		return
	}
	str := func(i int) string {
		var s string
		if i < len(req.Args) {
			_ = json.Unmarshal(req.Args[i], &s)
		}
		return s
	}
	// within answers the path to use, or os.ErrPermission and the path that was
	// asked for. A refusal that reported "" left the message saying a bare
	// " is outside the project", which names nothing the test can look for.
	// A path the caller wrote is the one it can find again, so that is what
	// comes back — including the absolute one it wrote, unchanged. A relative
	// path still joins the root, and '//x' is still absolute to filepath.IsAbs
	// on both platforms (a UNC path on Windows), so it is still refused rather
	// than read as relative to the root.
	within := func(path string) (string, error) {
		abs := path
		if !filepath.IsAbs(abs) {
			abs = filepath.Join(p.root, filepath.FromSlash(abs))
		}
		abs = filepath.Clean(abs)
		rel, err := filepath.Rel(p.root, abs)
		if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			return path, os.ErrPermission
		}
		return abs, nil
	}

	switch req.Op {
	case "readFileSync":
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"error": refusal(path)})
			return
		}
		b, err := os.ReadFile(path)
		if err != nil {
			writeJSON(w, map[string]any{"error": err.Error()})
			return
		}
		var enc string
		if len(req.Args) > 1 {
			_ = json.Unmarshal(req.Args[1], &enc)
		}
		if enc != "" {
			writeJSON(w, map[string]any{"value": string(b)})
			return
		}
		writeJSON(w, map[string]any{"value": b})
	case "existsSync":
		// A path outside the project does not exist as far as the page is
		// concerned: existsSync answers false rather than throwing, which is
		// what a test's skipIf on a fixture path reads.
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"value": false})
			return
		}
		_, serr := os.Stat(path)
		writeJSON(w, map[string]any{"value": serr == nil})
	case "readdirSync":
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"error": refusal(path)})
			return
		}
		ents, err := os.ReadDir(path)
		if err != nil {
			writeJSON(w, map[string]any{"error": err.Error()})
			return
		}
		// withFileTypes decides the shape, and only that: a caller that sent no
		// options still gets the bare names every other test already reads.
		var withTypes bool
		if len(req.Args) > 1 {
			_ = json.Unmarshal(req.Args[1], &withTypes)
		}
		if !withTypes {
			names := make([]string, 0, len(ents))
			for _, e := range ents {
				names = append(names, e.Name())
			}
			writeJSON(w, map[string]any{"value": names})
			return
		}
		entries := make([]map[string]any, 0, len(ents))
		for _, e := range ents {
			entries = append(entries, map[string]any{"name": e.Name(), "dir": e.IsDir()})
		}
		writeJSON(w, map[string]any{"value": entries})
	case "statSync":
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"error": refusal(path)})
			return
		}
		st, err := os.Stat(path)
		if err != nil {
			writeJSON(w, map[string]any{"error": err.Error()})
			return
		}
		writeJSON(w, map[string]any{"value": map[string]any{
			"size":    st.Size(),
			"mtimeMs": float64(st.ModTime().UnixNano()) / 1e6,
			"dir":     st.IsDir(),
		}})
	case "writeFileSync":
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"error": refusal(path)})
			return
		}
		if err := os.WriteFile(path, []byte(str(1)), 0o644); err != nil {
			writeJSON(w, map[string]any{"error": err.Error()})
			return
		}
		writeJSON(w, map[string]any{"value": true})
	case "mkdirSync":
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"error": refusal(path)})
			return
		}
		if err := os.MkdirAll(path, 0o755); err != nil {
			writeJSON(w, map[string]any{"error": err.Error()})
			return
		}
		writeJSON(w, map[string]any{"value": true})
	case "rmSync":
		path, err := within(str(0))
		if err != nil {
			writeJSON(w, map[string]any{"error": refusal(path)})
			return
		}
		if err := os.RemoveAll(path); err != nil {
			writeJSON(w, map[string]any{"error": err.Error()})
			return
		}
		writeJSON(w, map[string]any{"value": true})
	default:
		writeJSON(w, map[string]any{"error": "aetox fs bridge: " + req.Op + " is not provided"})
	}
}

// refusal is what a page reads when node:fs reached for a path the project
// does not own. It names the path the test asked for, so the failure points at
// a line in the test rather than at the bridge.
func refusal(path string) string {
	if path == "" {
		return "aetox fs bridge: a path outside the project was refused"
	}
	return "aetox fs bridge: " + path + " is outside the project"
}

func writeJSON(w http.ResponseWriter, v any) {
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(v)
}
