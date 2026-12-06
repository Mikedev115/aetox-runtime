package bundle

import (
	"fmt"
	"regexp"

	"github.com/evanw/esbuild/pkg/api"
)

// The svelte compiler does not read TypeScript: the vite build hands the script
// block to svelte-preprocess, which runs the TypeScript compiler. This is that
// step done with esbuild's TypeScript transform — the component arrives at the
// compiler as plain JavaScript, with the lang attribute removed.

var (
	scriptRe  = regexp.MustCompile(`(?is)<script([^>]*)>(.*?)</script>`)
	tsLangRe  = regexp.MustCompile(`(?is)\blang\s*=\s*(?:"ts"|'ts'|ts(?:\s|$))`)
)

// stripTS rewrites every <script lang="ts"> block to JavaScript. A component
// without TypeScript comes back byte-identical.
func stripTS(src []byte, name string) ([]byte, error) {
	spans := scriptRe.FindAllSubmatchIndex(src, -1)
	if len(spans) == 0 {
		return src, nil
	}
	out := append([]byte(nil), src...)
	// Back to front: an earlier replacement keeps the later spans valid.
	for i := len(spans) - 1; i >= 0; i-- {
		m := spans[i]
		attrs := string(src[m[2]:m[3]])
		if !tsLangRe.MatchString(attrs) {
			continue
		}
		body := string(src[m[4]:m[5]])
		// verbatimModuleSyntax keeps every import: a component imported in the
		// script and used in the markup is "unused" to a TypeScript-only pass,
		// and dropping it leaves the compiler's output calling an undefined name.
		res := api.Transform(body, api.TransformOptions{
			Loader:     api.LoaderTS,
			Target:     api.ES2022,
			TsconfigRaw: `{"compilerOptions":{"verbatimModuleSyntax":true}}`,
		})
		if len(res.Errors) > 0 {
			return nil, fmt.Errorf("%s: %s", name, formatMessages(res.Errors))
		}
		// lang="ts" stays: svelte 5 reads it as "this component's expressions
		// are TypeScript", and the markup uses casts of its own
		// ({... as OrgRead}). Dropping it makes the compiler parse that markup
		// as JavaScript and fail on the first `as`.
		repl := "<script" + attrs + ">" + string(res.Code) + "</script>"
		out = append(out[:m[0]], append([]byte(repl), out[m[1]:]...)...)
	}
	return out, nil
}
