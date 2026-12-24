//! Which names of a test file the factory of a `vi.mock` in it reaches for.
//!
//! A factory becomes a module of its own, and there the names of the file around
//! it are gone: `vi.mock("./flags", () => ({ useFlags: () => flags }))` with a
//! `const flags` above. The module imports them back from the test file. In one
//! bundle that is the variable itself, read when the factory's function runs, and
//! too early a read is the same ReferenceError vitest gives.

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use std::collections::BTreeSet;
use std::path::Path;

/// Under which name the test file gives `name` away.
pub fn exported(name: &str) -> String {
    format!("__aetoxTop_{name}")
}

/// (values declared or imported at the top, names nobody in `src` declares)
fn names(src: &str, kind: SourceType) -> Option<(BTreeSet<String>, BTreeSet<String>)> {
    let a = Allocator::default();
    let parsed = Parser::new(&a, src, kind).parse();
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    let s = SemanticBuilder::new().build(&parsed.program).semantic.into_scoping();
    let top = s
        .iter_bindings_in(s.root_scope_id())
        .filter(|id| {
            let f = s.symbol_flags(*id);
            f.can_be_referenced_by_value() && !f.is_type_import() && !f.is_ambient()
        })
        .map(|id| s.symbol_name(id).to_string())
        .collect();
    let free = s.root_unresolved_references().keys().map(|k| k.to_string()).collect();
    Some((top, free))
}

/// For each factory, what it takes from the file it is written in.
pub fn outer(file: &str, src: &str, factories: &[&str]) -> Vec<Vec<String>> {
    let none = || vec![Vec::new(); factories.len()];
    if factories.iter().all(|f| f.is_empty()) {
        return none();
    }
    let kind = SourceType::from_path(Path::new(file)).unwrap_or_else(|_| SourceType::tsx());
    let Some((top, _)) = names(src, kind) else { return none() };
    let one = |f: &&str| {
        if f.is_empty() {
            return Vec::new();
        }
        let free = names(&format!("({f})"), kind).map(|n| n.1).unwrap_or_default();
        // `vi` is in the mock's module already.
        free.into_iter().filter(|n| n != "vi" && top.contains(n)).collect()
    };
    factories.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_factory_takes_values_of_its_file_and_no_more() {
        let src = "import React, { type FC } from 'react'\nimport type { T } from './t'\nconst flags = { a: 1 }\nlet { x, y: z } = flags as any\nfunction help() {}\ninterface I {}\n";
        let f = ["() => ({ a: () => flags, b: (p: T) => <i>{p}</i>, c: React })", "(flags) => flags", "async () => { const x = 1; return { x, z, help, I: 2, vi, gone } }", ""];
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(outer("a.test.tsx", src, &f), [v(&["React", "flags"]), v(&[]), v(&["help", "z"]), v(&[])]);
    }
}
