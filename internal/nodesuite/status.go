package nodesuite

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

// Status is what Node's own test/parallel/parallel.status says about a test.
//
// Read the way tools/test.py:1331 ReadConfigurationInto reads it: sections
// introduced by [condition], rules of the form "name: OUTCOME[, OUTCOME]",
// # comments and blank lines dropped before parsing (tools/utils.py
// ReadLinesFrom). Only the two outcomes that change what this runner does are
// kept: SKIP (Node does not run it here) and FAIL (Node expects it to fail).
type Status struct {
	Skip       bool
	ExpectFail bool
	Reason     string // the rule that decided it, for the report
}

// statusFile is parallel.status plus the platform the conditions are
// evaluated against.
type statusFile struct {
	entries map[string]Status
}

// Platform is the $system/$arch pair Node's status conditions are written
// against. It is not GOOS/GOARCH: Node's own tools/utils.py GuessOS maps
// 'Windows' to win32 and 'Darwin' to macos, and every condition in
// parallel.status is written in those words ([$system==win32], [$system==linux]).
// tools/test.py's ARCH_GUESS uses x64 for amd64, not go's amd64.
func Platform() (system, arch string) {
	system = runtime.GOOS
	switch system {
	case "windows":
		system = "win32"
	case "darwin":
		system = "macos"
	}
	switch runtime.GOARCH {
	case "amd64":
		arch = "x64"
	case "386":
		arch = "ia32"
	default:
		arch = runtime.GOARCH
	}
	return system, arch
}

// LoadStatus reads <root>/test/parallel/parallel.status. A missing file is not
// an error: it means Node excluded nothing for this section.
func LoadStatus(root string) (*statusFile, error) {
	sf := &statusFile{entries: map[string]Status{}}
	path := filepath.Join(root, "test", "parallel", "parallel.status")
	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return sf, nil
		}
		return nil, err
	}
	system, arch := Platform()
	env := map[string]string{"system": system, "arch": arch}

	// Sections in these files are flat, not nested: each [condition] header
	// starts a new one and replaces the current condition (test.py:1341
	// appends a new Section; the last rule for a name wins).
	currentTrue := true
	for _, raw := range strings.Split(string(data), "\n") {
		line := stripComment(raw)
		if line == "" {
			continue
		}
		if strings.HasPrefix(line, "[") && strings.HasSuffix(line, "]") {
			currentTrue = evalCondition(line[1:len(line)-1], env)
			continue
		}
		name, outcomes, ok := splitRule(line)
		if !ok || !currentTrue {
			continue
		}
		st := sf.entries[name]
		changes := false
		for _, o := range strings.Split(outcomes, ",") {
			switch strings.ToUpper(strings.TrimSpace(o)) {
			case "SKIP":
				st.Skip = true
				changes = true
			case "FAIL":
				st.ExpectFail = true
				changes = true
			}
		}
		// Only a rule that decided something is quoted as the reason; a
		// later "PASS, FLAKY" line must not overwrite the SKIP that did the
		// work. Outcomes are unioned across sections, as in test.py.
		if changes {
			st.Reason = strings.TrimSpace(line)
		}
		sf.entries[name] = st
	}
	return sf, nil
}

// Lookup answers for a test name without its extension, which is how
// parallel.status keys tests (tools/test.py:1530 NormalizePath strips it).
func (s *statusFile) Lookup(testName string) Status {
	if s == nil {
		return Status{}
	}
	key := strings.TrimSuffix(testName, filepath.Ext(testName))
	return s.entries[key]
}

func stripComment(line string) string {
	if i := strings.IndexByte(line, '#'); i >= 0 {
		line = line[:i]
	}
	return strings.TrimSpace(line)
}

// splitRule matches test.py:1326 RULE_PATTERN, \s*([^: ]*)\s*:(.*).
func splitRule(line string) (name, value string, ok bool) {
	i := strings.IndexByte(line, ':')
	if i <= 0 {
		return "", "", false
	}
	name = strings.TrimSpace(line[:i])
	value = line[i+1:]
	if name == "" || strings.ContainsAny(name, " \t") {
		return "", "", false
	}
	return name, value, true
}

// --- condition evaluation -------------------------------------------------
//
// A section header is boolean logic over outcome sets (tools/test.py
// ParseCondition / Operation.GetOutcomes): a $variable stands for the set
// holding its value, a bare word stands for itself, "true" is a non-empty set
// and "false" is the empty one, && intersects, || and , union, == holds when
// the two sets intersect and != when they do not. An unparseable or unclosed
// condition evaluates false, which makes its section's SKIPs not apply -- the
// conservative direction, because the test is then run rather than dropped.

func evalCondition(expr string, env map[string]string) bool {
	p := &condParser{tokens: tokenizeCondition(expr), env: env}
	set := p.parseOr()
	return p.pos >= len(p.tokens) && len(set) > 0
}

type condParser struct {
	tokens []string
	pos    int
	env    map[string]string
}

func tokenizeCondition(s string) []string {
	var out []string
	for i := 0; i < len(s); {
		c := s[i]
		switch {
		case c == ' ' || c == '\t':
			i++
		case c == '(' || c == ')' || c == ',':
			out = append(out, string(c))
			i++
		case c == '&' && i+1 < len(s) && s[i+1] == '&':
			out = append(out, "&&")
			i += 2
		case c == '|' && i+1 < len(s) && s[i+1] == '|':
			out = append(out, "||")
			i += 2
		case c == '=' && i+1 < len(s) && s[i+1] == '=':
			out = append(out, "==")
			i += 2
		case c == '!' && i+1 < len(s) && s[i+1] == '=':
			out = append(out, "!=")
			i += 2
		case c == '$':
			j := i + 1
			for j < len(s) && isWordByte(s[j]) {
				j++
			}
			out = append(out, "$"+strings.ToLower(s[i+1:j]))
			i = j
		case isWordByte(c):
			j := i
			for j < len(s) && isWordByte(s[j]) {
				j++
			}
			out = append(out, strings.ToLower(s[i:j]))
			i = j
		default:
			i++
		}
	}
	return out
}

func isWordByte(c byte) bool {
	return c == '_' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9'
}

func (p *condParser) peek() string {
	if p.pos < len(p.tokens) {
		return p.tokens[p.pos]
	}
	return ""
}

var condTrue = map[string]struct{}{"1": {}}

func (p *condParser) parseOr() map[string]struct{} {
	left := p.parseAnd()
	for {
		t := p.peek()
		if t != "||" && t != "," {
			return left
		}
		p.pos++
		right := p.parseAnd()
		// A fresh map, never in place: left can be the shared condTrue set
		// (parseAtomic returns it for "true"), and adding a word to it would
		// make every later "true" section match that word too.
		merged := make(map[string]struct{}, len(left)+len(right))
		for k := range left {
			merged[k] = struct{}{}
		}
		for k := range right {
			merged[k] = struct{}{}
		}
		left = merged
	}
}

func (p *condParser) parseAnd() map[string]struct{} {
	left := p.parseCmp()
	for p.peek() == "&&" {
		p.pos++
		left = intersect(left, p.parseCmp())
	}
	return left
}

func (p *condParser) parseCmp() map[string]struct{} {
	left := p.parseAtomic()
	for {
		switch p.peek() {
		case "if":
			// "a if b" selects a when b holds; in a section header the shape
			// never occurs, so b is parsed and discarded.
			p.pos++
			p.parseAtomic()
		case "==", "!=":
			op := p.peek()
			p.pos++
			right := p.parseAtomic()
			inter := intersect(left, right)
			if (op == "==") == (len(inter) > 0) {
				left = condTrue
			} else {
				left = map[string]struct{}{}
			}
		default:
			return left
		}
	}
}

func (p *condParser) parseAtomic() map[string]struct{} {
	t := p.peek()
	switch {
	case t == "":
		return map[string]struct{}{}
	case t == "(":
		p.pos++
		v := p.parseOr()
		if p.peek() != ")" {
			return map[string]struct{}{} // unclosed: treat as false
		}
		p.pos++
		return v
	case t == "true":
		p.pos++
		return condTrue
	case t == "false":
		p.pos++
		return map[string]struct{}{}
	default:
		p.pos++
		if strings.HasPrefix(t, "$") {
			if v, ok := p.env[strings.TrimPrefix(t, "$")]; ok {
				return map[string]struct{}{v: {}}
			}
			return map[string]struct{}{}
		}
		return map[string]struct{}{t: {}}
	}
}

func intersect(a, b map[string]struct{}) map[string]struct{} {
	out := map[string]struct{}{}
	for k := range a {
		if _, ok := b[k]; ok {
			out[k] = struct{}{}
		}
	}
	return out
}
