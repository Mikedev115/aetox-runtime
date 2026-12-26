//! TypeScript -> JavaScript: the full transform, and the map back to the source.
//!
//! `strip.rs` only blanked type syntax out in place, which is why an enum, a
//! namespace, a constructor parameter property or a decorator had to be
//! refused: running them means emitting code that is not in the file.
//! `oxc_parser` and `oxc_transformer` emit that code, and this module hands V8
//! the result.
//!
//! What a transform costs is the source's shape: `interface Shape {` and its
//! body vanish, a one-line namespace turns into four. V8's
//! `Message::get_line_number` reports the line in the text it compiled, so a
//! throw would name a line of the generated file and not of the file the person
//! wrote. `oxc_codegen`'s source map is kept for exactly that: [`remap`] turns a
//! generated position back into the source position that produced it, and
//! `module.rs` asks before it reports a location.
//!
//! Two choices are worth stating because they are not the obvious ones:
//!
//! * Decorators are lowered with the `experimentalDecorators` rules whatever
//!   their flavour. oxc's transformer implements that lowering only — stage-3
//!   decorators are passed through untouched, and V8 has no decorator support
//!   at all, so a passed-through `@deco` is a syntax error rather than a
//!   working program. Lowering is the one behaviour that runs.
//! * The helpers that lowering calls (`decorate`, `decorateParam`,
//!   `toPropertyKey`) are prepended to the file rather than imported from a
//!   package: `@oxc-project/runtime` is an npm dependency this runtime has no
//!   business requiring. They are the TypeScript/`tslib` implementations, which
//!   is the shape oxc's calls are built for.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use oxc_transformer::{
    DecoratorOptions, HelperLoaderMode, HelperLoaderOptions, JsxOptions, JsxRuntime,
    TransformOptions, Transformer, TypeScriptOptions,
};

/// Why a `.ts` file could not be turned into JavaScript.
///
/// `what` is the word after `unsupported-syntax:` in the job's error code, and
/// `line`/`col` are positions in the file the person wrote, not in the output.
pub struct TransformError {
    pub what: &'static str,
    pub line: u32,
    pub col: u32,
    pub detail: String,
}

impl TransformError {
    pub fn code(&self) -> String {
        format!("unsupported-syntax:{}", self.what)
    }
}

/// One file's answer to "which source line produced generated line N".
///
/// Built from the codegen's source map, one entry per generated line. A line
/// with no mapping of its own, and every line before the first mapping, carries
/// the previous line forward, so a breakpoint in a generated blank line still
/// names something the person can find.
struct LineMap {
    src_line: Vec<u32>,
    col: Vec<(u32, u32)>,
}

/// Line maps of the files this process has transformed, by the name V8 knows
/// the script by. `module.rs` registers through [`transform`]; the error paths
/// ask [`remap`].
static MAPS: OnceLock<Mutex<HashMap<String, LineMap>>> = OnceLock::new();

fn maps() -> &'static Mutex<HashMap<String, LineMap>> {
    MAPS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Turn a position in a transformed file back into the position in the source.
///
/// `None` means "no opinion" — the name was never transformed by this process,
/// or it was transformed into the same shape it arrived in — and the caller
/// keeps V8's own numbers.
pub fn remap(file: &str, line: u32, col: u32) -> Option<(u32, u32)> {
    let g = maps().lock().ok()?;
    let map = g.get(file)?;
    let i = line.checked_sub(1)? as usize;
    let &src = map.src_line.get(i)?;
    if src == u32::MAX {
        return None;
    }
    let (dst_col, src_col) = map.col.get(i).copied().unwrap_or((0, 0));
    // The mapping names the token the generated column starts at; a column past
    // it is carried across by the same distance, which is what the map means.
    let d = col.saturating_sub(1).saturating_sub(dst_col);
    Some((src + 1, src_col + d + 1))
}

/// TypeScript (or TSX) in, JavaScript out, and the line map kept.
///
/// `path` decides the dialect (`SourceType` reads `.ts`, `.tsx`, `.mts`, `.cts`
/// and their JavaScript spellings off the extension) and names the file in the
/// source map. `display` is the name `module.rs` gives the script in V8, and is
/// the key [`remap`] looks up.
pub fn transform(src: &str, path: &Path, display: &str) -> Result<String, TransformError> {
    transform_with(src, path, display, false)
}

/// `metadata` writes the types of what a decorator stands on beside it, as tsc's
/// `emitDecoratorMetadata` does: Nest finds by them what a constructor is to get.
pub fn transform_with(src: &str, path: &Path, display: &str, metadata: bool) -> Result<String, TransformError> {
    let source_type = SourceType::from_path(path).unwrap_or_else(|_| SourceType::ts());
    let allocator = Allocator::default();

    let parsed = Parser::new(&allocator, src, source_type).parse();
    if let Some(d) = parsed.diagnostics.first() {
        let (line, col) = diag_pos(src, d);
        return Err(TransformError {
            what: "syntax",
            line,
            col,
            detail: d.message.to_string(),
        });
    }
    let mut program = parsed.program;

    // `with_enum_eval` is not an optimisation: the enum transform asserts on a
    // scoping built without it, because emitted members depend on the computed
    // values of the members before them.
    let scoping = SemanticBuilder::new()
        .with_enum_eval(true)
        .build(&program)
        .semantic
        .into_scoping();

    let options = TransformOptions {
        typescript: TypeScriptOptions::default(),
        // Legacy rules: the only decorator lowering oxc implements, and V8
        // parses no decorator syntax at all.
        decorator: DecoratorOptions {
            legacy: true,
            emit_decorator_metadata: metadata,
            strict_null_checks: true,
        },
        // `babelHelpers.<name>` in the output, defined by us below, instead of
        // an `import` from `@oxc-project/runtime`.
        helper_loader: HelperLoaderOptions {
            mode: HelperLoaderMode::External,
            ..Default::default()
        },
        // Classic `React.createElement`. The automatic runtime imports
        // `react/jsx-runtime`, which nothing in this runtime resolves, so a
        // `.tsx` file would fail on its own `import` rather than on its JSX.
        // A `@jsxRuntime` pragma still overrides this, as it does in tsc.
        jsx: JsxOptions {
            runtime: JsxRuntime::Classic,
            ..Default::default()
        },
        ..Default::default()
    };

    let transformer = Transformer::new(&allocator, path, &options);
    let out = transformer.build_with_scoping(scoping, &mut program);
    if let Some(d) = out.diagnostics.first() {
        let (line, col) = diag_pos(src, d);
        return Err(TransformError {
            what: "transform",
            line,
            col,
            detail: d.message.to_string(),
        });
    }
    #[allow(deprecated)]
    let helpers: Vec<&'static str> = out.helpers_used.keys().map(|h| h.name()).collect();

    let cg = Codegen::new()
        .with_options(CodegenOptions {
            // No `sourceMappingURL` is appended by codegen; asking for a path
            // only asks for the map itself, which we keep in memory.
            source_map_path: Some(path.to_path_buf()),
            ..Default::default()
        })
        .with_source_text(src);
    let built = cg.build(&program);
    let code = built.code;

    // The helpers go above the file, so every generated line moves down by the
    // number of lines they take. A hashbang has to stay the first line, so they
    // go below it when one is there.
    let prefix = helper_prefix(&helpers);
    let mut body = code;
    let mut shift = 0usize;
    if !prefix.is_empty() {
        shift = prefix.matches('\n').count();
        body = if body.starts_with("#!") {
            let cut = body.find('\n').map(|i| i + 1).unwrap_or(body.len());
            format!("{}{}{}", &body[..cut], prefix, &body[cut..])
        } else {
            format!("{prefix}{body}")
        };
    }

    let generated_lines = body.lines().count();
    if let Some(map) = built.map.map(|m| build_line_map(&m, generated_lines, shift)) {
        if let Ok(mut g) = maps().lock() {
            // A host runs job after job, and the same path can come back with
            // different content. An entry from an earlier version of the file
            // is worse than no entry, so an identity map removes rather than
            // skips.
            if map.is_identity() {
                g.remove(display);
            } else {
                g.insert(display.to_string(), map);
            }
        }
    }
    Ok(body)
}

impl LineMap {
    /// True when the output is the input line for line — nothing to remap.
    fn is_identity(&self) -> bool {
        self.src_line
            .iter()
            .enumerate()
            .all(|(i, &s)| s == i as u32)
    }
}

/// Read the codegen's source map into "generated line -> source line".
///
/// `shift` is how many lines were prepended above the generated code, so the
/// table is indexed by the line numbers V8 will report, not by the ones the
/// codegen counted.
fn build_line_map(map: &oxc_sourcemap::SourceMap<'_>, lines: usize, shift: usize) -> LineMap {
    let mut src_line = vec![u32::MAX; lines];
    let mut col = vec![(0u32, 0u32); lines];
    for t in map.get_tokens() {
        let Some(i) = (t.get_dst_line() as usize).checked_add(shift) else {
            continue;
        };
        let Some(slot) = src_line.get_mut(i) else {
            continue;
        };
        // The first token on a line is the one a position on that line is
        // nearest to, which is the mapping a debugger would use.
        if *slot == u32::MAX {
            *slot = t.get_src_line();
            col[i] = (t.get_dst_col(), t.get_src_col());
        }
    }
    // Carry the previous line forward, so generated lines the map does not name
    // (blank lines, closing braces) still land somewhere real.
    let mut last = 0u32;
    for s in src_line.iter_mut() {
        if *s == u32::MAX {
            *s = last;
        } else {
            last = *s;
        }
    }
    LineMap { src_line, col }
}

/// Where a diagnostic points, as a 1-based line and column in `src`.
fn diag_pos(src: &str, d: &oxc_diagnostics::OxcDiagnostic) -> (u32, u32) {
    let Some(label) = d.labels.first() else {
        return (1, 1);
    };
    let off = (label.offset() as usize).min(src.len());
    let mut line = 1u32;
    let mut col = 1u32;
    for &b in src.as_bytes()[..off].iter() {
        if b == b'\n' {
            line += 1;
            col = 1;
        } else if (b & 0xc0) != 0x80 {
            // Count characters, not bytes, so a Thai identifier is one column.
            col += 1;
        }
    }
    (line, col)
}

/// The `var babelHelpers = {...};` block for the helpers the transform asked
/// for, or nothing when it asked for none (which is every file without a
/// decorator).
fn helper_prefix(helpers: &[&str]) -> String {
    let mut out = String::new();
    let mut any = false;
    for name in helpers {
        if let Some(body) = helper_body(name) {
            if !any {
                out.push_str("var babelHelpers = {\n");
                any = true;
            }
            out.push_str(body);
        }
    }
    if any {
        out.push_str("};\n");
    }
    out
}

/// The implementations, spelled as TypeScript's own emitted helpers so that the
/// call shapes oxc generates mean what they mean under `tsc`.
fn helper_body(name: &str) -> Option<&'static str> {
    Some(match name {
        // oxc emits `_decorate([...], target, key, desc)`; this is `__decorate`.
        "decorate" => concat!(
            "\tdecorate: function (decorators, target, key, desc) {\n",
            "\t\tvar c = arguments.length, r = c < 3 ? target : desc === null ? desc = Object.getOwnPropertyDescriptor(target, key) : desc, d;\n",
            "\t\tif (typeof Reflect === \"object\" && typeof Reflect.decorate === \"function\") r = Reflect.decorate(decorators, target, key, desc);\n",
            "\t\telse for (var i = decorators.length - 1; i >= 0; i--) if (d = decorators[i]) r = (c < 3 ? d(r) : c > 3 ? d(target, key, r) : d(target, key)) || r;\n",
            "\t\treturn c > 3 && r && Object.defineProperty(target, key, r), r;\n",
            "\t},\n",
        ),
        // `_decorateParam(i, dec)` -> `__param`.
        "decorateParam" => concat!(
            "\tdecorateParam: function (paramIndex, decorator) {\n",
            "\t\treturn function (target, key) { decorator(target, key, paramIndex); };\n",
            "\t},\n",
        ),
        // `__metadata`: nothing where the program has not loaded reflect-metadata.
        "decorateMetadata" => concat!(
            "\tdecorateMetadata: function (k, v) {\n",
            "\t\tif (typeof Reflect === \"object\" && typeof Reflect.metadata === \"function\") return Reflect.metadata(k, v);\n",
            "\t\treturn function () {};\n",
            "\t},\n",
        ),
        // `__toPropertyKey`, which is what a computed key on an `accessor`
        // needs before it can be used as a property name.
        "toPropertyKey" => concat!(
            "\ttoPropertyKey: function (k) {\n",
            "\t\tvar t = typeof k;\n",
            "\t\tif (t === \"symbol\" || t === \"string\") return k;\n",
            "\t\tif (t === \"object\" && k !== null && typeof k[Symbol.toPrimitive] === \"function\") {\n",
            "\t\t\tvar p = k[Symbol.toPrimitive](\"string\");\n",
            "\t\t\treturn typeof p === \"symbol\" ? p : String(p);\n",
            "\t\t}\n",
            "\t\treturn String(k);\n",
            "\t},\n",
        ),
        _ => return None,
    })
}
