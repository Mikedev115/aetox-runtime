package bundle

import (
	"fmt"
	"regexp"
	"strings"
)

// ref is one <script type="module"> or <link rel="stylesheet"> in an entry
// page, with the byte span of the URL it names so the page can be rewritten in
// place after the build says where that module landed.
type ref struct {
	url        string // as written, e.g. "/src/main.ts"
	kind       string // "script" or "link"
	start, end int    // byte span of the attribute value inside the file
}

// page is one HTML entry point.
type page struct {
	name string // file name at the root, e.g. "index.html"
	src  []byte
	refs []ref
}

var (
	tagRe  = regexp.MustCompile(`(?is)<(script|link)\b[^>]*>`)
	attrRe = regexp.MustCompile(`(?is)\b(src|href)\s*=\s*("([^"]*)"|'([^']*)')`)
	typeRe = regexp.MustCompile(`(?is)\btype\s*=\s*("module"|'module'|module\b)`)
	relRe  = regexp.MustCompile(`(?is)\brel\s*=\s*("stylesheet"|'stylesheet'|stylesheet\b)`)
)

// parsePage finds the module scripts and stylesheets of one HTML file, in file
// order. A URL that leaves the project (http:, //, data:) is skipped: the build
// inputs of a bundled app are always local.
func parsePage(name string, src []byte) (*page, error) {
	p := &page{name: name, src: src}
	for _, tag := range tagRe.FindAllIndex(src, -1) {
		text := string(src[tag[0]:tag[1]])
		kind := strings.ToLower(text[1:strings.IndexAny(text, " \t\r\n>")])
		switch kind {
		case "script":
			if !typeRe.MatchString(text) {
				continue
			}
		case "link":
			if !relRe.MatchString(text) {
				continue
			}
		default:
			continue
		}
		at := attrRe.FindStringSubmatchIndex(text)
		if at == nil {
			continue
		}
		// at[6] is the value inside double quotes, at[8] inside single quotes;
		// either way it is the span the rewrite replaces in place.
		var value string
		var vs, ve int
		switch {
		case at[6] >= 0:
			vs, ve = at[6], at[7]
		case at[8] >= 0:
			vs, ve = at[8], at[9]
		default:
			continue
		}
		value = text[vs:ve]
		if value == "" || strings.HasPrefix(value, "//") ||
			strings.Contains(value, "://") || strings.HasPrefix(value, "data:") {
			continue
		}
		p.refs = append(p.refs, ref{url: value, kind: kind, start: tag[0] + vs, end: tag[0] + ve})
	}
	return p, nil
}

// rewrite returns the page with every entry URL replaced by the file the build
// emitted for it. A URL the build did not emit is left exactly as written, so a
// page never ends up pointing at a file that does not exist silently — the
// caller compares the file list against the build's.
func (p *page) rewrite(emitted, cssFor map[string]string) ([]byte, error) {
	out := append([]byte(nil), p.src...)
	type span struct {
		start, end int
		to         string
	}
	var spans []span
	for _, r := range p.refs {
		file := strings.TrimPrefix(r.url, "/")
		name, ok := emitted[strings.TrimPrefix(file, "./")]
		if !ok {
			return nil, fmt.Errorf("%s: %q was not emitted by the build", p.name, r.url)
		}
		spans = append(spans, span{r.start, r.end, "/" + name})
	}
	// Back to front so earlier spans keep their offsets.
	for i := len(spans) - 1; i >= 0; i-- {
		s := spans[i]
		out = append(out[:s.start], append([]byte(s.to), out[s.end:]...)...)
	}

	// Styles that came in through a script are a file of their own; without a
	// link to it the page draws unstyled while every other check still passes.
	// vite's plugin adds this link; this is the same step.
	var extra []string
	for _, r := range p.refs {
		if r.kind != "script" {
			continue
		}
		css, ok := cssFor[strings.TrimPrefix(strings.TrimPrefix(r.url, "/"), "./")]
		if ok && css != "" {
			extra = append(extra, `<link rel="stylesheet" href="/`+css+`" />`)
		}
	}
	if len(extra) > 0 {
		if i := strings.Index(strings.ToLower(string(out)), "</head>"); i >= 0 {
			block := []byte(strings.Join(extra, "\n    ") + "\n  ")
			out = append(out[:i], append(block, out[i:]...)...)
		}
	}
	return out, nil
}
