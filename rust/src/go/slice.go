// Which test files of a package one -run pattern needs. aetox-rt builds this
// once with the person's go and asks it before it compiles a big package.
//
//	slice DIR PATTERN [FILE...]     FILE: kept last time, kept again if it is there
//
// It answers {"keep":[...],"drop":[...]}, names without the folder. An empty
// drop means: compile everything, there is nothing to gain or it is not sure.
package main

import (
	"encoding/json"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"sync"
)

type file struct {
	name    string
	defines []string        // names at package level
	uses    map[string]bool // names it takes from elsewhere
	methods [][2]string     // type and name
	selects map[string]bool // what stands behind a dot
	always  bool            // it does something by being there
	hit     bool
	outside bool // package x_test
	bad     bool
}

func main() {
	dir, pattern := os.Args[1], os.Args[2]
	names, _ := filepath.Glob(filepath.Join(escape(dir), "*_test.go"))
	files := read(names, top(pattern))
	last := map[string]bool{}
	for _, n := range os.Args[3:] {
		last[n] = true
	}
	keep, drop := []string{}, []string{}
	if files != nil {
		keep, drop = slice(files, last)
	}
	json.NewEncoder(os.Stdout).Encode(map[string][]string{"keep": keep, "drop": drop})
}

func escape(dir string) string {
	if runtime.GOOS == "windows" {
		return strings.ReplaceAll(dir, "[", "[[]")
	}
	return regexp.MustCompile(`[*?\[\\]`).ReplaceAllString(dir, `\$0`)
}

// top is the part of a -run pattern that is matched against the test itself:
// up to the first slash that is not in brackets.
func top(p string) *regexp.Regexp {
	square, round := 0, 0
	for i := 0; i < len(p); i++ {
		switch p[i] {
		case '\\':
			i++
		case '[':
			square++
		case ']':
			square = max(0, square-1)
		case '(':
			if square == 0 {
				round++
			}
		case ')':
			if square == 0 {
				round--
			}
		case '|':
			// testing splits at this one too, and what follows a slash
			// before it is not ours to sort out.
			if square == 0 && round == 0 && strings.Contains(p, "/") {
				return nil
			}
		case '/':
			if square == 0 && round == 0 {
				p = p[:i]
			}
		}
	}
	re, err := regexp.Compile(p)
	if err != nil {
		return nil
	}
	return re
}

func read(names []string, re *regexp.Regexp) []*file {
	if re == nil {
		return nil
	}
	files := make([]*file, len(names))
	var wg sync.WaitGroup
	gate := make(chan bool, max(1, runtime.NumCPU()/2))
	for i, n := range names {
		wg.Add(1)
		gate <- true
		go func() { defer wg.Done(); files[i] = parse(n, re); <-gate }()
	}
	wg.Wait()
	hit := false
	for _, f := range files {
		// A test package beside the package needs the whole package compiled
		// for the check of its types, and then nothing is saved.
		if f.bad || f.outside {
			return nil
		}
		hit = hit || f.hit
	}
	if !hit {
		return nil
	}
	return files
}

func parse(path string, re *regexp.Regexp) *file {
	f := &file{name: filepath.Base(path), uses: map[string]bool{}, selects: map[string]bool{}}
	t, err := parser.ParseFile(token.NewFileSet(), path, nil, 0)
	if err != nil {
		f.bad = true
		return f
	}
	f.outside = strings.HasSuffix(t.Name.Name, "_test")
	for _, u := range t.Unresolved {
		f.uses[u.Name] = true
	}
	ast.Inspect(t, func(n ast.Node) bool {
		if s, ok := n.(*ast.SelectorExpr); ok {
			f.selects[s.Sel.Name] = true
		}
		return true
	})
	for _, i := range t.Imports {
		// An import for its effect, and C.
		if i.Name != nil && i.Name.Name == "_" || i.Path.Value == `"C"` {
			f.always = true
		}
	}
	for _, d := range t.Decls {
		switch d := d.(type) {
		case *ast.FuncDecl:
			if d.Recv != nil && len(d.Recv.List) == 1 {
				f.methods = append(f.methods, [2]string{receiver(d.Recv.List[0].Type), d.Name.Name})
				continue
			}
			f.defines = append(f.defines, d.Name.Name)
			switch n := d.Name.Name; {
			case n == "init" || n == "TestMain":
				f.always = true
			case strings.HasPrefix(n, "Test") || strings.HasPrefix(n, "Example") || strings.HasPrefix(n, "Fuzz"):
				f.hit = f.hit || re.MatchString(n)
			}
		case *ast.GenDecl:
			for _, s := range d.Specs {
				switch s := s.(type) {
				case *ast.TypeSpec:
					f.defines = append(f.defines, s.Name.Name)
				case *ast.ValueSpec:
					for _, n := range s.Names {
						f.defines = append(f.defines, n.Name)
					}
					for _, v := range s.Values {
						f.always = f.always || acts(v)
					}
				}
			}
		}
	}
	return f
}

// Calls that only make a value. Any other call of a package variable may leave
// something behind that a test sees, so its file stays.
var makes = map[string]bool{"errors.New": true, "fmt.Errorf": true, "fmt.Sprintf": true, "regexp.MustCompile": true, "strings.Repeat": true, "strings.NewReplacer": true, "strings.Join": true, "time.Date": true, "time.Unix": true, "time.Duration": true, "filepath.Join": true, "path.Join": true, "make": true, "new": true, "len": true, "append": true, "string": true, "int": true, "int64": true, "float64": true, "byte": true}

func acts(v ast.Expr) (yes bool) {
	ast.Inspect(v, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.FuncLit:
			return false // runs when somebody calls it
		case *ast.UnaryExpr:
			yes = yes || n.Op == token.ARROW
		case *ast.CallExpr:
			switch f := n.Fun.(type) {
			case *ast.Ident:
				yes = yes || !makes[f.Name]
			case *ast.SelectorExpr:
				x, ok := f.X.(*ast.Ident)
				yes = yes || !ok || !makes[x.Name+"."+f.Sel.Name]
			case *ast.ArrayType, *ast.MapType:
			default:
				yes = true
			}
		}
		return !yes
	})
	return
}

func receiver(e ast.Expr) string {
	for {
		switch x := e.(type) {
		case *ast.StarExpr:
			e = x.X
		case *ast.ParenExpr:
			e = x.X
		case *ast.IndexExpr:
			e = x.X
		case *ast.IndexListExpr:
			e = x.X
		case *ast.Ident:
			return x.Name
		default:
			return ""
		}
	}
}

func slice(files []*file, last map[string]bool) (keep, drop []string) {
	by, named, of := map[string][]*file{}, map[string][]*file{}, map[string][]*file{}
	for _, f := range files {
		for _, d := range f.defines {
			by[d] = append(by[d], f)
		}
	}
	for _, f := range files {
		for _, m := range f.methods {
			// A method on a type of the package itself changes that type, also
			// for code that finds out by asking for an interface.
			f.always = f.always || by[m[0]] == nil
			of[m[0]] = append(of[m[0]], f)
			named[m[1]] = append(named[m[1]], f)
		}
	}
	in, todo := map[*file]bool{}, []*file{}
	add := func(f *file) {
		if !in[f] {
			in[f] = true
			todo = append(todo, f)
		}
	}
	for _, f := range files {
		if f.hit || f.always || last[f.name] {
			add(f)
		}
	}
	for len(todo) > 0 {
		f := todo[len(todo)-1]
		todo = todo[:len(todo)-1]
		for u := range f.uses {
			for _, d := range by[u] {
				add(d)
			}
		}
		for u := range f.selects {
			for _, d := range named[u] {
				add(d)
			}
		}
		for _, d := range f.defines {
			for _, o := range of[d] {
				add(o)
			}
		}
	}
	keep, drop = []string{}, []string{}
	for _, f := range files {
		if in[f] {
			keep = append(keep, f.name)
		} else {
			drop = append(drop, f.name)
		}
	}
	return
}
