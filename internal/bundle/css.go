package bundle

import (
	"os"
	"regexp"

	"github.com/evanw/esbuild/pkg/api"
)

// KaTeX ships every font three times — woff2, woff and ttf — and its stylesheet
// names all three, so a build without this emits all of them. The app runs on
// WebView2 (Chromium), which has read woff2 since 2014; the other two exist for
// browsers it will never run in. This is the vite plugin the harness already
// carried (desktop/frontend/vite.config.ts:42-49), moved into the bundler.
var katexFontRe = regexp.MustCompile(`(?s),\s*url\([^)]+\.(?:woff|ttf)\)\s*format\("(?:woff|truetype)"\)`)

func katexPlugin() api.Plugin {
	return api.Plugin{
		Name: "katex-woff2-only",
		Setup: func(build api.PluginBuild) {
			build.OnLoad(api.OnLoadOptions{Filter: `(?i)katex.*\.css$`}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				if args.Namespace != "file" {
					return api.OnLoadResult{}, nil
				}
				raw, err := os.ReadFile(args.Path)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				code := katexFontRe.ReplaceAllString(string(raw), "")
				return api.OnLoadResult{Contents: &code, Loader: api.LoaderCSS, WatchFiles: []string{args.Path}}, nil
			})
		},
	}
}
