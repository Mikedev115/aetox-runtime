//! TypeScript type stripping, strip-only, byte offsets preserved.
//!
//! Every byte of type syntax becomes a space; newlines (and every other byte)
//! stay at their exact offset, so V8's line/column are the source's.

pub struct StripError {
    pub what: &'static str,
    pub line: u32,
    pub col: u32,
    pub detail: String,
}

impl StripError {
    pub fn code(&self) -> String {
        format!("unsupported-syntax:{}", self.what)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K {
    Ident,
    Num,
    Str,
    Tpl,
    Re,
    P,
    Ws,
    Lc,
    Bc,
}

#[derive(Clone, Copy)]
struct Tok {
    k: K,
    s: usize,
    e: usize,
}

fn is_id_start(c: u8) -> bool {
    c == b'_' || c == b'$' || c.is_ascii_alphabetic() || c >= 0x80
}

fn is_id_part(c: u8) -> bool {
    is_id_start(c) || c.is_ascii_digit()
}

const OPS: [&str; 22] = [
    "...", "===", "!==", "**=", "&&=", "||=", "??=", "=>", "==", "!=", "+=", "-=", "*=", "/=", "%=",
    "&=", "|=", "^=", "**", "++", "--", "??",
];

fn lex(b: &[u8]) -> Vec<Tok> {
    let n = b.len();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0usize;
    // last significant token kind+text, for the regex-vs-division decision
    let mut prev_val = false;
    while i < n {
        let c = b[i];
        if c == b'\n' || c == b' ' || c == b'\t' || c == b'\r' || c == 0x0b || c == 0x0c {
            let s = i;
            while i < n && matches!(b[i], b'\n' | b' ' | b'\t' | b'\r' | 0x0b | 0x0c) {
                i += 1;
            }
            out.push(Tok { k: K::Ws, s, e: i });
            continue;
        }
        if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            let s = i;
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            out.push(Tok { k: K::Lc, s, e: i });
            continue;
        }
        if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let s = i;
            i += 2;
            while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(n);
            out.push(Tok { k: K::Bc, s, e: i });
            continue;
        }
        if is_id_start(c) {
            let s = i;
            i += 1;
            while i < n && is_id_part(b[i]) {
                i += 1;
            }
            let word = &b[s..i];
            prev_val = !matches!(
                word,
                b"return"
                    | b"typeof"
                    | b"case"
                    | b"in"
                    | b"of"
                    | b"delete"
                    | b"void"
                    | b"instanceof"
                    | b"new"
                    | b"do"
                    | b"else"
                    | b"yield"
                    | b"await"
                    | b"throw"
            );
            out.push(Tok { k: K::Ident, s, e: i });
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && i + 1 < n && b[i + 1].is_ascii_digit()) {
            let s = i;
            i += 1;
            while i < n {
                let d = b[i];
                if d.is_ascii_alphanumeric() || d == b'.' || d == b'_' {
                    if d == b'e' || d == b'E' {
                        i += 1;
                        if i < n && (b[i] == b'+' || b[i] == b'-') {
                            i += 1;
                        }
                        continue;
                    }
                    i += 1;
                } else {
                    break;
                }
            }
            prev_val = true;
            out.push(Tok { k: K::Num, s, e: i });
            continue;
        }
        if c == b'"' || c == b'\'' {
            let s = i;
            let q = c;
            i += 1;
            while i < n && b[i] != q {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(n);
            prev_val = true;
            out.push(Tok { k: K::Str, s, e: i });
            continue;
        }
        if c == b'`' {
            let s = i;
            i += 1;
            while i < n && b[i] != b'`' {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(n);
            prev_val = true;
            out.push(Tok { k: K::Tpl, s, e: i });
            continue;
        }
        if c == b'/' && !prev_val {
            let s = i;
            i += 1;
            let mut in_class = false;
            while i < n {
                let d = b[i];
                if d == b'\\' {
                    i += 2;
                    continue;
                }
                if d == b'\n' {
                    break;
                }
                if d == b'[' {
                    in_class = true;
                } else if d == b']' {
                    in_class = false;
                } else if d == b'/' && !in_class {
                    i += 1;
                    break;
                }
                i += 1;
            }
            while i < n && is_id_part(b[i]) {
                i += 1;
            }
            prev_val = true;
            out.push(Tok { k: K::Re, s, e: i });
            continue;
        }
        // punctuation
        let s = i;
        let mut len = 1usize;
        for op in OPS {
            if b[i..].starts_with(op.as_bytes()) {
                len = op.len();
                break;
            }
        }
        i += len;
        prev_val = matches!(&b[s..i], b")" | b"]" | b"}" | b"++" | b"--");
        out.push(Tok { k: K::P, s, e: i });
    }
    out
}

pub fn strip_ts(src: &str) -> Result<String, StripError> {
    let b = src.as_bytes();
    let toks = lex(b);
    let mut sig: Vec<usize> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if !matches!(t.k, K::Ws | K::Lc | K::Bc) {
            sig.push(i);
        }
    }
    refusals(b, &toks, &sig)?;
    let mut st = Strip {
        b,
        toks,
        sig,
        mask: vec![false; b.len()],
        params: Vec::new(),
    };
    st.run();
    let mut out = Vec::with_capacity(b.len());
    for (i, &c) in b.iter().enumerate() {
        if st.mask[i] && c != b'\n' && c != b'\r' {
            out.push(b' ');
        } else {
            out.push(c);
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn line_col(b: &[u8], off: usize) -> (u32, u32) {
    let mut line = 1u32;
    let mut col = 1u32;
    for &c in b.iter().take(off) {
        if c == b'\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn text<'a>(b: &'a [u8], t: &Tok) -> &'a [u8] {
    &b[t.s..t.e]
}

const MODIFIERS: [&str; 8] = [
    "public",
    "private",
    "protected",
    "readonly",
    "abstract",
    "override",
    "declare",
    "static",
];

fn refusals(b: &[u8], toks: &[Tok], sig: &[usize]) -> Result<(), StripError> {
    let n = sig.len();
    let tk = |k: usize| -> &Tok { &toks[sig[k]] };
    let tx = |k: usize| -> &[u8] { text(b, &toks[sig[k]]) };
    let mut k = 0usize;
    while k < n {
        let t = tk(k);
        let w = tx(k);
        if t.k == K::P && w == b"@" {
            let (line, col) = line_col(b, t.s);
            return Err(StripError {
                what: "decorator",
                line,
                col,
                detail: "decorators are not supported".into(),
            });
        }
        // enum / const enum
        if t.k == K::Ident
            && w == b"enum"
            && k + 2 < n
            && tk(k + 1).k == K::Ident
            && tx(k + 2) == b"{"
        {
            let (line, col) = line_col(b, t.s);
            return Err(StripError {
                what: "enum",
                line,
                col,
                detail: "enum is not supported".into(),
            });
        }
        // namespace X { / module X {
        if t.k == K::Ident
            && (w == b"namespace" || w == b"module")
            && k + 2 < n
            && matches!(tk(k + 1).k, K::Ident | K::Str)
            && tx(k + 2) == b"{"
        {
            let (line, col) = line_col(b, t.s);
            return Err(StripError {
                what: "namespace",
                line,
                col,
                detail: "namespace/module is not supported".into(),
            });
        }
        // constructor parameter properties
        if t.k == K::Ident && w == b"constructor" && k + 1 < n && tx(k + 1) == b"(" {
            let mut j = k + 2;
            let mut depth = 0i32;
            while j < n {
                let wj = tx(j);
                if wj == b"(" || wj == b"[" || wj == b"{" {
                    depth += 1;
                } else if wj == b")" || wj == b"]" || wj == b"}" {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                } else if depth == 0 && tk(j).k == K::Ident {
                    let ms = std::str::from_utf8(wj).unwrap_or("");
                    if matches!(ms, "public" | "private" | "protected" | "readonly")
                        && j + 1 < n
                        && tk(j + 1).k == K::Ident
                    {
                        let (line, col) = line_col(b, tk(j).s);
                        return Err(StripError {
                            what: "parameter-property",
                            line,
                            col,
                            detail: "constructor parameter properties are not supported".into(),
                        });
                    }
                }
                j += 1;
            }
        }
        k += 1;
    }
    Ok(())
}

struct Strip<'a> {
    b: &'a [u8],
    toks: Vec<Tok>,
    sig: Vec<usize>,
    mask: Vec<bool>,
    params: Vec<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Block,
    Object,
    Class,
    Paren,
    Bracket,
}

impl<'a> Strip<'a> {
    fn n(&self) -> usize {
        self.sig.len()
    }
    fn tok(&self, i: usize) -> &Tok {
        &self.toks[self.sig[i]]
    }
    fn w(&self, i: usize) -> &'a [u8] {
        text(self.b, &self.toks[self.sig[i]])
    }
    fn is(&self, i: usize, s: &[u8]) -> bool {
        i < self.n() && self.w(i) == s
    }
    fn ident(&self, i: usize) -> bool {
        i < self.n() && self.tok(i).k == K::Ident
    }
    fn blank_tok(&mut self, i: usize) {
        if i >= self.n() {
            return;
        }
        let (s, e) = {
            let t = self.tok(i);
            (t.s, t.e)
        };
        for m in self.mask.iter_mut().take(e).skip(s) {
            *m = true;
        }
    }
    fn blank_range(&mut self, a: usize, b: usize) {
        for i in a..b.min(self.n()) {
            self.blank_tok(i);
        }
    }

    fn run(&mut self) {
        let n = self.n();
        let mut stack: Vec<Ctx> = Vec::new();
        let mut spec: Vec<bool> = Vec::new();
        let mut ternary: Vec<u32> = vec![0];
        let mut paren_params: Vec<bool> = Vec::new();
        let mut decl = false;
        let mut decl_stack: Vec<bool> = Vec::new();
        let mut i = 0usize;
        let mut guard = 0usize;
        while i < n {
            guard += 1;
            if guard > 400_000 {
                break;
            }
            let w = self.w(i);
            let ctx = *stack.last().unwrap_or(&Ctx::Block);
            // ---- statement level: interface / type alias / declare / abstract
            if self.tok(i).k == K::Ident {
                let at_start = i == 0 || {
                    let p = self.w(i - 1);
                    p == b";" || p == b"{" || p == b"}"
                };
                if w == b"interface" && (at_start || i > 0 && self.w(i - 1) == b"export") {
                    i = self.blank_statement(i);
                    continue;
                }
                if w == b"type" && at_start && self.ident(i + 1) {
                    let nx = self.w(i + 1);
                    if nx != b"typeof" || self.is(i + 2, b"=") {
                        i = self.blank_statement(i);
                        continue;
                    }
                }
                if w == b"declare" && at_start {
                    let closed = self.is(i + 1, b"module")
                        || self.is(i + 1, b"namespace")
                        || self.is(i + 1, b"global")
                        || self.is(i + 1, b"const")
                        || self.is(i + 1, b"let")
                        || self.is(i + 1, b"var")
                        || self.is(i + 1, b"function")
                        || self.is(i + 1, b"class")
                        || self.is(i + 1, b"abstract")
                        || self.is(i + 1, b"type")
                        || self.is(i + 1, b"interface");
                    if closed {
                        i = self.blank_statement(i);
                        continue;
                    }
                }
                // type-only import / export
                if w == b"import" && self.is(i + 1, b"type") && !self.is(i + 2, b"from") {
                    i = self.blank_statement(i);
                    continue;
                }
                if w == b"export" && self.is(i + 1, b"type") && !self.is(i + 2, b"=") {
                    i = self.blank_statement(i);
                    continue;
                }
                if w == b"import" || w == b"export" {
                    if let Some(next) = self.blank_inline_type_specifiers(i) {
                        i = next;
                        continue;
                    }
                }
            }
            // ---- openers
            if w == b"{" {
                decl_stack.push(decl);
                decl = false;
                stack.push(self.brace_kind(i, ctx, &stack));
                let is_spec = i > 0 && matches!(self.w(i - 1), b"import" | b"export");
                spec.push(is_spec);
                ternary.push(0);
                i += 1;
                continue;
            }
            if w == b"(" {
                let is_params = self.looks_like_params(i, ctx);
                paren_params.push(is_params);
                decl_stack.push(decl);
                decl = false;
                stack.push(Ctx::Paren);
                spec.push(false);
                ternary.push(0);
                self.params.push(is_params);
                i += 1;
                continue;
            }
            if w == b"[" {
                decl_stack.push(decl);
                decl = false;
                stack.push(Ctx::Bracket);
                spec.push(false);
                ternary.push(0);
                i += 1;
                continue;
            }
            if w == b")" || w == b"]" || w == b"}" {
                stack.pop();
                spec.pop();
                ternary.pop();
                if !ternary.is_empty() {
                    let l = ternary.len() - 1;
                    ternary[l] = 0;
                }
                decl = decl_stack.pop().unwrap_or(false);
                if w == b")" {
                    paren_params.pop();
                }
                // return type after a parameter list, or class heritage end
                i += 1;
                if self.is(i, b":") && !self.is(i + 1, b":") {
                    let term = self.arrow_terminates(i);
                    self.blank_tok(i);
                    i = self.skip_type(i + 1, term);
                    continue;
                }
                continue;
            }
            // ---- operators
            if w == b"?" && !ternary.is_empty() {
                let l = ternary.len() - 1;
                if self.is(i + 1, b":") {
                    // optional member/parameter marker
                    self.blank_tok(i);
                    i += 1;
                    continue;
                }
                ternary[l] += 1;
                i += 1;
                continue;
            }
            if w == b":" {
                if !self.is(i + 1, b":") {
                    // A colon outside any ternary is an annotation or an object
                    // key. Indexing the empty stack here read ternary[len-1] as
                    // usize::MAX and aborted the host.
                    if let Some(top) = ternary.last_mut() {
                        if *top > 0 {
                            *top -= 1;
                            i += 1;
                            continue;
                        }
                    }
                    let ty = match ctx {
                        Ctx::Object => false,
                        Ctx::Class => true,
                        Ctx::Paren => *paren_params.last().unwrap_or(&false),
                        Ctx::Block | Ctx::Bracket => decl,
                    };
                    if ty {
                        self.blank_tok(i);
                        let term = false;
                        i = self.skip_type(i + 1, term);
                        continue;
                    }
                }
                i += 1;
                continue;
            }
            if w == b"=" || w == b";" {
                decl = false;
                i += 1;
                continue;
            }
            if w == b"const" || w == b"let" || w == b"var" {
                if self.tok(i).k == K::Ident {
                    decl = true;
                }
                i += 1;
                continue;
            }
            // ---- as / satisfies
            if self.tok(i).k == K::Ident && (w == b"as" || w == b"satisfies") {
                let prev_val = i > 0
                    && (matches!(
                        self.tok(i - 1).k,
                        K::Ident | K::Num | K::Str | K::Tpl | K::Re
                    ) || matches!(self.w(i - 1), b")" | b"]" | b"}" | b"!"));
                let star = i > 1 && self.w(i - 1) == b"*";
                let in_spec = *spec.last().unwrap_or(&false);
                if prev_val && !star && !in_spec {
                    self.blank_tok(i);
                    i = self.skip_type_until_end(i + 1);
                    continue;
                }
                i += 1;
                continue;
            }
            // ---- non-null assertion
            if w == b"!" && i > 0 {
                let prev = i - 1;
                let adjacent = self.tok(prev).e == self.tok(i).s;
                let pv = matches!(self.tok(prev).k, K::Ident | K::Num | K::Str | K::Tpl)
                    || matches!(self.w(prev), b")" | b"]" | b"}");
                if adjacent && pv && !self.is(i + 1, b"=") {
                    self.blank_tok(i);
                    i += 1;
                    continue;
                }
                i += 1;
                continue;
            }
            // ---- class modifiers
            if ctx == Ctx::Class
                && self.tok(i).k == K::Ident
                && MODIFIERS.iter().any(|m| m.as_bytes() == w)
                && self.class_member_start(i)
            {
                // keep `static`; blank the rest
                if w != b"static" {
                    self.blank_tok(i);
                }
                i += 1;
                continue;
            }
            // ---- implements clause
            if w == b"implements" && self.tok(i).k == K::Ident && self.in_class_header(i) {
                let start = i;
                let mut j = i + 1;
                let mut depth = 0i32;
                while j < n {
                    let wj = self.w(j);
                    if wj == b"<" || wj == b"(" || wj == b"[" {
                        depth += 1;
                    } else if wj == b">" || wj == b")" || wj == b"]" {
                        depth -= 1;
                    } else if wj == b"{" && depth == 0 {
                        break;
                    }
                    j += 1;
                }
                self.blank_range(start, j);
                i = j;
                continue;
            }
            // ---- generics
            if w == b"<" && i > 0 {
                if let Some(end) = self.try_generic(i) {
                    self.blank_range(i, end);
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }

    fn brace_kind(&self, i: usize, ctx: Ctx, _stack: &[Ctx]) -> Ctx {
        // `class X {` / `implements ... {` / after: class body
        let mut j = i;
        while j > 0 {
            j -= 1;
            let w = self.w(j);
            if w == b"class" || w == b"interface" || w == b"implements" {
                return Ctx::Class;
            }
            if w == b";" || w == b"{" || w == b"}" || w == b"=>" || w == b"=" {
                break;
            }
            if w == b"(" || w == b")" {
                break;
            }
        }
        if i == 0 {
            return Ctx::Block;
        }
        let p = i - 1;
        let pw = self.w(p);
        let object_like = matches!(
            pw,
            b"=" | b"(" | b"," | b":" | b"[" | b"?" | b"||" | b"&&" | b"??" | b"return" | b"=>"
        ) || matches!(pw, b"+")
            || matches!(pw, b"-");
        if object_like && pw != b"=>" {
            return Ctx::Object;
        }
        if pw == b"=>" {
            return Ctx::Block;
        }
        if self.tok(p).k == K::Ident && matches!(pw, b"yield" | b"await") {
            return Ctx::Object;
        }
        if ctx == Ctx::Class && pw == b"}" {
            return Ctx::Block;
        }
        Ctx::Block
    }

    fn looks_like_params(&self, i: usize, ctx: Ctx) -> bool {
        if i == 0 {
            return true;
        }
        let p = i - 1;
        let pw = self.w(p);
        if pw == b"function" || pw == b"constructor" || pw == b"catch" {
            return true;
        }
        if matches!(
            pw,
            b"for" | b"if" | b"while" | b"switch" | b"with" | b"return" | b"typeof"
        ) {
            return false;
        }
        if self.tok(p).k == K::Ident {
            if p > 0 {
                let b1 = self.w(p - 1);
                if b1 == b"function" {
                    return true;
                }
                if b1 == b"async" && p > 1 && self.w(p - 2) == b"function" {
                    return true;
                }
                if b1 == b"." || b1 == b"new" {
                    return false;
                }
            }
            return matches!(ctx, Ctx::Class | Ctx::Object);
        }
        if pw == b")" || pw == b"]" {
            return false;
        }
        true
    }

    fn in_class_header(&self, i: usize) -> bool {
        let mut j = i;
        while j > 0 {
            j -= 1;
            let w = self.w(j);
            if w == b"class" {
                return true;
            }
            if matches!(w, b";" | b"{" | b"}" | b"=" | b"=>" | b")") {
                return false;
            }
        }
        false
    }

    fn type_atom_before(&self, j: usize) -> bool {
        if j == 0 {
            return false;
        }
        let p = j - 1;
        matches!(self.tok(p).k, K::Ident | K::Num | K::Str | K::Tpl)
            || matches!(self.w(p), b">" | b"]" | b")" | b"}")
    }

    fn arrow_terminates(&self, colon: usize) -> bool {
        // `(a): T => ...` — walk back to the `)` that precedes the colon
        if colon == 0 || self.w(colon - 1) != b")" {
            return false;
        }
        let mut depth = 0i32;
        let mut j = colon - 1;
        loop {
            let w = self.w(j);
            if w == b")" {
                depth += 1;
            } else if w == b"(" {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            if j == 0 {
                return false;
            }
            j -= 1;
        }
        if j == 0 {
            return true;
        }
        let before = self.w(j - 1);
        if before == b"function" {
            return false;
        }
        if before == b"async" && j >= 2 {
            let b2 = self.w(j - 2);
            if b2 == b"=" || b2 == b"(" || b2 == b"," || b2 == b";" || b2 == b"return" {
                return true;
            }
        }
        if self.tok(j - 1).k == K::Ident {
            let t = before;
            // `function f(` / `f(` at statement level: not an arrow
            if matches!(
                t,
                b"function" | b"class" | b"constructor" | b"get" | b"set" | b"static"
            ) {
                return false;
            }
            return false;
        }
        !matches!(before, b")" | b"]")
    }

    fn class_member_start(&self, i: usize) -> bool {
        if i == 0 {
            return true;
        }
        let pw = self.w(i - 1);
        pw == b";" || pw == b"{" || pw == b"}" || pw == b"(" || pw == b","
    }

    fn blank_statement(&mut self, start: usize) -> usize {
        let n = self.n();
        let mut j = start;
        let mut depth = 0i32;
        let mut closed: Option<usize> = None;
        let mut end: Option<usize> = None;
        while j < n {
            let w = self.w(j);
            if w == b"{" || w == b"(" || w == b"[" {
                depth += 1;
            } else if w == b"}" || w == b")" || w == b"]" {
                depth -= 1;
                if depth <= 0 {
                    depth = 0;
                    if w == b"}" {
                        closed = Some(j + 1);
                    }
                }
            } else if depth == 0 && w == b";" {
                end = Some(j + 1);
                break;
            } else if depth == 0 && j > start {
                let prev = self.tok(j - 1);
                let cur = self.tok(j);
                if self.b[prev.e..cur.s].contains(&b'\n') {
                    end = Some(closed.unwrap_or(j));
                    break;
                }
            }
            j += 1;
        }
        let end = end.unwrap_or_else(|| closed.unwrap_or(n));
        self.blank_range(start, end);
        end
    }

    fn blank_inline_type_specifiers(&mut self, start: usize) -> Option<usize> {
        let n = self.n();
        let mut j = start + 1;
        while j < n {
            let w = self.w(j);
            if w == b";" {
                return None;
            }
            if w == b"{" {
                break;
            }
            if w == b"from" || w == b"=" || w == b"*" {
                return None;
            }
            j += 1;
        }
        if j >= n {
            return None;
        }
        // walk the braces of the specifier list
        let mut k = j + 1;
        let mut changed = false;
        while k < n && self.w(k) != b"}" {
            if self.is(k, b"type") && self.ident(k + 1) {
                let mut e = k + 1;
                while e < n && self.w(e) != b"," && self.w(e) != b"}" {
                    e += 1;
                }
                let trail_comma = self.is(e, b",");
                let end = if trail_comma { e + 1 } else { e };
                self.blank_range(k, end);
                changed = true;
                k = end;
                continue;
            }
            k += 1;
        }
        if changed {
            Some(k)
        } else {
            None
        }
    }

    fn try_generic(&self, i: usize) -> Option<usize> {
        let n = self.n();
        // A type argument list cannot begin at byte 0: there is no token before
        // it, and i - 1 there wraps to usize::MAX — the panic that killed the
        // host on a file whose first word looked like one.
        if i == 0 {
            return None;
        }
        let prev = i - 1;
        let pw = self.w(prev);
        let prev_ok = self.tok(prev).k == K::Ident
            || matches!(pw, b")" | b"]" | b"=" | b"(" | b"," | b"return" | b"=>" | b";" | b"{");
        if !prev_ok {
            return None;
        }
        let mut depth = 0i32;
        let mut j = i;
        while j < n {
            let w = self.w(j);
            if w == b"<" {
                depth += 1;
            } else if w == b">" {
                depth -= 1;
                if depth == 0 {
                    let after = j + 1;
                    if after >= n {
                        return Some(after);
                    }
                    let aw = self.w(after);
                    let ok = matches!(aw, b"(" | b")" | b"," | b";" | b"." | b"=" | b"]" | b"}")
                        || self.tok(after).k == K::Tpl
                        || matches!(aw, b"extends" | b"implements" | b"{" | b"=>");
                    return if ok { Some(after) } else { None };
                }
            } else if matches!(w, b";" | b"{" | b"}" | b"&&" | b"||" | b"??") {
                return None;
            }
            j += 1;
        }
        None
    }

    fn skip_type(&mut self, start: usize, term_arrow: bool) -> usize {
        let n = self.n();
        let mut j = start;
        let mut depth = 0i32;
        while j < n {
            let w = self.w(j);
            if w == b"{" && depth == 0 && j > start && self.type_atom_before(j) {
                break;
            }
            if w == b"(" || w == b"[" || w == b"{" || w == b"<" {
                depth += 1;
                self.blank_tok(j);
                j += 1;
                continue;
            }
            if w == b")" || w == b"]" || w == b"}" || w == b">" {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                self.blank_tok(j);
                j += 1;
                continue;
            }
            if depth == 0 {
                if matches!(w, b"," | b";" | b"=" | b")" | b"]" | b"}") {
                    break;
                }
                if w == b"=>" {
                    if term_arrow {
                        break;
                    }
                    j += 1;
                    continue;
                }
                if j > start {
                    let prev = self.tok(j - 1);
                    let cur = self.tok(j);
                    let prev_atom = matches!(prev.k, K::Ident | K::Num | K::Str | K::Tpl)
                        || matches!(self.w(j - 1), b">" | b"]" | b")" | b"}");
                    let prev_prefix = matches!(
                        self.w(j - 1),
                        b"typeof" | b"keyof" | b"readonly" | b"infer" | b"unique" | b"asserts"
                            | b"new"
                            | b"abstract"
                            | b"import"
                            | b"global"
                            | b"is"
                    );
                    if prev_atom && !prev_prefix && cur.k == K::Ident {
                        break;
                    }
                    if prev_atom && !prev_prefix && cur.k == K::Num {
                        break;
                    }
                }
            }
            self.blank_tok(j);
            j += 1;
        }
        j
    }

    fn skip_type_until_end(&mut self, start: usize) -> usize {
        let n = self.n();
        let mut j = start;
        let mut depth = 0i32;
        while j < n {
            let w = self.w(j);
            if w == b"(" || w == b"[" || w == b"{" || w == b"<" {
                depth += 1;
            } else if w == b")" || w == b"]" || w == b"}" || w == b">" {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            } else if depth == 0 && matches!(w, b"," | b";" | b"=" | b"?" | b":") {
                break;
            } else if depth == 0 && j > start {
                let prev = self.tok(j - 1);
                let cur = self.tok(j);
                let prev_atom = matches!(prev.k, K::Ident | K::Num | K::Str | K::Tpl)
                    || matches!(self.w(j - 1), b">" | b"]" | b")" | b"}");
                let prev_prefix = matches!(
                    self.w(j - 1),
                    b"typeof" | b"keyof" | b"readonly" | b"infer" | b"unique" | b"asserts" | b"is"
                );
                if prev_atom && !prev_prefix && cur.k == K::Ident {
                    break;
                }
            }
            self.blank_tok(j);
            j += 1;
        }
        j
    }
}
