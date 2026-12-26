//! Which names of a test file the factory of a `vi.mock` in it reaches for.
//!
//! A factory becomes a module of its own, and there the names of the file around
//! it are gone: `vi.mock("./flags", () => ({ useFlags: () => flags }))` with a
//! `const flags` above. So the test file puts getters for them where the module
//! finds them, and each use in the factory asks there. It asks when the use runs;
//! one that runs too early is the ReferenceError vitest gives. An import from the
//! test file would say the same shorter, and is a circle that can wait for itself.

use crate::cli::go_quote;
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ImportDeclarationSpecifier, ObjectPropertyKind, Statement};
use oxc_ast::AstKind;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use std::collections::BTreeSet;
use std::path::Path;

const TOP: &str = "__aetoxTop";

fn kind_of(file: &str) -> SourceType {
    SourceType::from_path(Path::new(file)).unwrap_or_else(|_| SourceType::tsx())
}

/// Values declared or imported at the top of `src`.
pub fn top_names(file: &str, src: &str) -> BTreeSet<String> {
    let a = Allocator::default();
    let parsed = Parser::new(&a, src, kind_of(file)).parse();
    if !parsed.diagnostics.is_empty() {
        return BTreeSet::new();
    }
    let s = SemanticBuilder::new().build(&parsed.program).semantic.into_scoping();
    let ids = s.iter_bindings_in(s.root_scope_id()).filter(|id| {
        let f = s.symbol_flags(*id);
        f.can_be_referenced_by_value() && !f.is_type_import() && !f.is_ambient()
    });
    ids.map(|id| s.symbol_name(id).to_string()).collect()
}

/// Where `src` says `import.meta.url`, `.dirname` or `.filename`, and which of them.
/// In a string or a comment they are only text.
pub fn meta_places(file: &str, src: &str) -> Vec<(usize, usize, &'static str)> {
    let a = Allocator::default();
    let parsed = Parser::new(&a, src, kind_of(file)).parse();
    if !parsed.diagnostics.is_empty() {
        return Vec::new();
    }
    let sem = SemanticBuilder::new().with_build_nodes(true).build(&parsed.program).semantic;
    let places = sem.nodes().iter().filter_map(|n| {
        let AstKind::StaticMemberExpression(m) = n.kind() else { return None };
        if !matches!(m.object, Expression::ImportMeta(_)) {
            return None;
        }
        let name = ["url", "dirname", "filename"].into_iter().find(|k| m.property.name == *k)?;
        Some((m.span.start as usize, m.span.end as usize, name))
    });
    places.collect()
}

/// One `import.meta.glob(...)` of a file.
#[derive(Default, Debug)]
pub struct Glob {
    pub start: usize,
    pub end: usize,
    pub patterns: Vec<String>,
    pub eager: bool,
    pub exhaustive: bool,
    /// With its `?`.
    pub query: String,
    pub import: String,
}

/// Every `import.meta.glob(...)` of `src`, in order. What is not written out in the call
/// cannot be known here, and is an error as it is in Vite.
pub fn globs(file: &str, src: &str) -> Result<Vec<Glob>, String> {
    let a = Allocator::default();
    let parsed = Parser::new(&a, src, kind_of(file)).parse();
    if !parsed.diagnostics.is_empty() {
        return Ok(Vec::new());
    }
    let text = |e: Option<&Expression>| match e {
        Some(Expression::StringLiteral(s)) => s.value.as_str().map(String::from),
        Some(Expression::TemplateLiteral(t)) if t.expressions.is_empty() => t.quasis.first().map(|q| q.value.raw.to_string()),
        _ => None,
    };
    let sem = SemanticBuilder::new().with_build_nodes(true).build(&parsed.program).semantic;
    let mut out = Vec::new();
    for n in sem.nodes().iter() {
        let AstKind::CallExpression(call) = n.kind() else { continue };
        let Expression::StaticMemberExpression(m) = &call.callee else { continue };
        if !matches!(m.object, Expression::ImportMeta(_)) || m.property.name != "glob" {
            continue;
        }
        let mut g = Glob { start: call.span.start as usize, end: call.span.end as usize, ..Default::default() };
        let first = call.arguments.first().and_then(|x| x.as_expression());
        g.patterns = match first {
            Some(Expression::ArrayExpression(l)) => l.elements.iter().map(|e| text(e.as_expression())).collect::<Option<Vec<_>>>(),
            e => text(e).map(|t| vec![t]),
        }
        .ok_or("its patterns must be written out")?;
        match call.arguments.get(1).and_then(|x| x.as_expression()) {
            None if call.arguments.len() < 2 => {}
            Some(Expression::ObjectExpression(o)) => {
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else { return Err("its options must be written out".into()) };
                    let name = p.key.static_name();
                    let name = name.as_ref().and_then(|n| n.as_str()).unwrap_or_default();
                    let on = matches!(&p.value, Expression::BooleanLiteral(b) if b.value);
                    let said = text(Some(&p.value));
                    match (name, said) {
                        ("eager", None) => g.eager = on,
                        ("exhaustive", None) => g.exhaustive = on,
                        ("import", Some(s)) => g.import = s,
                        ("query", Some(s)) => g.query = s,
                        ("as", Some(s)) => {
                            if g.import.is_empty() && (s == "raw" || s == "url") {
                                g.import = "default".into();
                            }
                            g.query = s;
                        }
                        (n, _) => return Err(format!("its option {n} is not known here")),
                    }
                }
                if !g.query.is_empty() && !g.query.starts_with('?') {
                    g.query.insert(0, '?');
                }
            }
            _ => return Err("its options must be written out".into()),
        }
        out.push(g);
    }
    out.sort_by_key(|g| g.start);
    Ok(out)
}

/// `factory` with every use of a name in `top` asked for, and those names.
/// `own` are names the mock's module has itself.
pub fn reach(file: &str, factory: &str, top: &BTreeSet<String>, own: &[&str]) -> (String, BTreeSet<String>) {
    let same = || (factory.to_string(), BTreeSet::new());
    if factory.is_empty() || top.is_empty() {
        return same();
    }
    let a = Allocator::default();
    let src = format!("({factory}\n)");
    let parsed = Parser::new(&a, &src, kind_of(file)).parse();
    if !parsed.diagnostics.is_empty() {
        return same();
    }
    let sem = SemanticBuilder::new().with_build_nodes(true).build(&parsed.program).semantic;
    let (nodes, scoping) = (sem.nodes(), sem.scoping());
    let mut at: Vec<(usize, usize, String)> = Vec::new();
    let mut used = BTreeSet::new();
    for (name, ids) in scoping.root_unresolved_references() {
        let name = name.to_string();
        if own.contains(&name.as_str()) || !top.contains(&name) {
            continue;
        }
        for id in ids.iter() {
            let r = scoping.get_reference(*id);
            if !r.is_value() {
                continue;
            }
            let span = nodes.kind(r.node_id()).span();
            let short = matches!(nodes.parent_kind(r.node_id()), AstKind::ObjectProperty(p) if p.shorthand);
            let new = if short { format!("{name}: {TOP}.{name}") } else { format!("{TOP}.{name}") };
            at.push((span.start as usize, span.end as usize, new));
            used.insert(name.clone());
        }
    }
    at.sort();
    let mut out = String::with_capacity(src.len());
    let mut last = 1; // the bracket
    for (from, to, new) in at {
        out.push_str(&src[last..from]);
        out.push_str(&new);
        last = to;
    }
    out.push_str(&src[last..src.len() - 2]);
    (out, used)
}

/// Those of `names` that `src` declares with `let` or `var`: a factory may give
/// them a new value.
fn changeable(file: &str, src: &str, names: &BTreeSet<String>) -> BTreeSet<String> {
    let a = Allocator::default();
    let parsed = Parser::new(&a, src, kind_of(file)).parse();
    let s = SemanticBuilder::new().build(&parsed.program).semantic.into_scoping();
    let ids = s.iter_bindings_in(s.root_scope_id()).filter(|id| {
        let f = s.symbol_flags(*id);
        f.is_variable() && !f.is_const_variable()
    });
    ids.map(|id| s.symbol_name(id).to_string()).filter(|n| names.contains(n)).collect()
}

/// What the mock's module says before its factory.
pub fn asks(file: &str) -> String {
    format!(
        "const {TOP} = (() => {{ const top = (k) => {{ const t = globalThis.__aetoxTops?.[{}]; \
         if (!t || !(k in t)) throw new ReferenceError(\"Cannot access '\" + String(k) + \"' before initialization\"); return t }}; \
         return new Proxy({{}}, {{ get: (_, k) => top(k)[k], set: (_, k, v) => Reflect.set(top(k), k, v) }}) }})()\n",
        go_quote(file)
    )
}

/// The names of `names` that come from an import, each given as soon as that import
/// has run: where it ends, and a module that says so. A test's imports run one after
/// another, and a factory called by a later one may use what an earlier one brought.
pub fn gives_imports(file: &str, src: &str, names: &BTreeSet<String>) -> Vec<(usize, BTreeSet<String>, String)> {
    let a = Allocator::default();
    let parsed = Parser::new(&a, src, kind_of(file)).parse();
    let mut out = Vec::new();
    for st in &parsed.program.body {
        let Statement::ImportDeclaration(d) = st else { continue };
        if d.import_kind.is_type() {
            continue;
        }
        let mut brought = BTreeSet::new();
        let mut js = String::new();
        let Some(from) = d.source.value.as_str().map(go_quote) else { continue };
        for one in d.specifiers.iter().flatten() {
            let (local, line) = match one {
                ImportDeclarationSpecifier::ImportSpecifier(s) if s.import_kind.is_type() => continue,
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    let what = go_quote(s.imported.name().as_str());
                    (s.local.name.to_string(), format!("import {{ {what} as {} }} from {from}\n", s.local.name))
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                    (s.local.name.to_string(), format!("import {} from {from}\n", s.local.name))
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    (s.local.name.to_string(), format!("import * as {} from {from}\n", s.local.name))
                }
            };
            if names.contains(&local) {
                js.push_str(&line);
                brought.insert(local);
            }
        }
        if !brought.is_empty() {
            js.push_str(&gives(file, "", &brought));
            out.push((d.span.end as usize, brought, js));
        }
    }
    out
}

/// What the test file says first. On its first line, so that no line moves.
/// A name the factory may write has a setter; a write to any other fails there.
pub fn gives(file: &str, src: &str, names: &BTreeSet<String>) -> String {
    let set = changeable(file, src, names);
    let mut all: Vec<String> = names.iter().map(|n| format!("get {n}() {{ return {n} }}")).collect();
    all.extend(set.iter().map(|n| format!("set {n}(v) {{ {n} = v }}")));
    format!(
        "{{ const tops = globalThis.__aetoxTops ??= {{}}, file = {}; tops[file] = Object.defineProperties(tops[file] ?? {{}}, \
         Object.getOwnPropertyDescriptors({{ {} }})) }}; ",
        go_quote(file),
        all.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_meta_is_found_where_it_is_code() {
        let src = "// import.meta.url\nconst a = 'import.meta.url', b = import.meta\n  .url, c = <T,>(x: T) => import.meta.dirname\nimport.meta.env.url\n";
        let got: Vec<_> = meta_places("a.ts", src).into_iter().map(|(from, to, name)| (&src[from..to], name)).collect();
        assert_eq!(got, [("import.meta\n  .url", "url"), ("import.meta.dirname", "dirname")]);
        assert_eq!(meta_places("A.svelte", "export const u = import.meta.url").len(), 1);
    }

    #[test]
    fn a_factory_asks_for_what_it_takes_from_its_file() {
        let src = "import React, { type FC } from 'react'\nimport type { T } from './t'\nconst flags = { a: 1 }\nlet { x, y: z } = flags as any\nfunction help() {}\ninterface I {}\n";
        let top = top_names("a.test.tsx", src);
        assert_eq!(top.iter().map(String::as_str).collect::<Vec<_>>(), ["React", "flags", "help", "x", "z"]);
        let r = |f: &str| reach("a.test.tsx", f, &top, &["help"]).0;
        assert_eq!(r("() => ({ a: () => flags.a, flags, c: React })"), "() => ({ a: () => __aetoxTop.flags.a, flags: __aetoxTop.flags, c: __aetoxTop.React })");
        for f in ["(flags) => flags", "() => { const x = 1; return { x, help, I: 2, gone, y: a.flags } }", "(p: T) => <i>{p}</i>", ""] {
            assert_eq!(r(f), f);
        }
        assert_eq!(r("() => <x.y a={z}>t</x.y>"), "() => <__aetoxTop.x.y a={__aetoxTop.z}>t</__aetoxTop.x.y>");
        assert_eq!(r("() => { x++; z = 1 }"), "() => { __aetoxTop.x++; __aetoxTop.z = 1 }");
        let names = ["React", "flags", "x"].map(String::from).into();
        let out = gives("a.test.tsx", src, &names);
        assert!(out.contains("set x(v) { x = v }") && !out.contains("set flags") && !out.contains("set React"), "{out}");
        let got = gives_imports("a.test.tsx", src, &names);
        assert_eq!(got.len(), 1);
        assert!(src[..got[0].0].ends_with("from 'react'") && got[0].2.starts_with("import React from \"react\"\n"), "{:?}", got[0]);
    }
}
