//! Specifier resolution, from `oxc_resolver`.
//!
//! `docs/PORTING.md` puts the module resolver in Rust behind a crate, and this
//! is that crate: extension order, `main` fields, `exports`/`imports`
//! condition matching, self-references, the `node_modules` walk and the
//! realpath of the answer are one algorithm, and `oxc_resolver` (MIT,
//! <https://github.com/oxc-project/oxc-resolver>) is that algorithm.
//!
//! What stays here is only what is this runtime's own:
//!
//! - **where** a bare specifier may be found, because a job's world is not one
//!   tree: the importer's chain, the job's `node_modules`, the fetched package
//!   store (`.aetox-rt/store/node_modules`, `host.rs` job.store) and the Node
//!   golden tree (`.aetox-rt/node-svelte`);
//! - **which conditions** the caller is: an `import` position takes the
//!   `import` branch of an `exports` map, a `require` position the `require`
//!   one. Answering the wrong branch hands the CommonJS loader an ES module
//!   (`loader.rs:341` records the nanoid/postcss failure that taught this);
//! - the **ESM/CJS verdict** a resolved file needs, which is the one thing a
//!   package.json cannot always answer: `loader::mark_esm`.

use oxc_resolver::{ModuleType, ResolveOptions, Resolver};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The resolver for one caller: `require` selects the CommonJS condition set
/// and `main` only, the way Node does.
fn resolver(require: bool) -> &'static Resolver {
    static ESM: OnceLock<Resolver> = OnceLock::new();
    static CJS: OnceLock<Resolver> = OnceLock::new();
    if require {
        CJS.get_or_init(|| Resolver::new(options(true)))
    } else {
        ESM.get_or_init(|| Resolver::new(options(false)))
    }
}

fn options(require: bool) -> ResolveOptions {
    let strings = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<String>>();
    ResolveOptions {
        // The runtime executes TypeScript sources as source (`transform::transform`),
        // so an extensionless request finds `.ts` where Node finds `.js`. This
        // is the only place the list is wider than Node's, and it is ordered
        // the way `loader::probe_file` ordered it: TypeScript first, because a
        // `.js` beside a `.ts` of the same name is the build output of it.
        extensions: if require {
            // A require keeps Node's order (`require(X)` is .js, .json, .node)
            // and only reaches TypeScript when none of them exists.
            strings(&[".js", ".json", ".node", ".ts", ".mts", ".tsx"])
        } else {
            strings(&[".ts", ".tsx", ".mts", ".js", ".mjs", ".json", ".node"])
        },
        main_files: strings(&["index"]),
        // `module` is a bundler field Node never reads. It stays as the
        // fallback for a package that ships an ESM build and no `main` — never
        // ahead of `main`, because a package that has both was loaded through
        // `main` by Node and its `module` build is a file Node never reads
        // (the note at `loader.rs:461` records punycode, fflate and
        // @testing-library/dom failing the other way round).
        main_fields: if require {
            strings(&["main"])
        } else {
            strings(&["main", "module"])
        },
        // `node` is on for both callers; `default` is unconditional in the
        // exports algorithm, so it is not listed. `browser` and `types` never
        // match, exactly as before.
        condition_names: if require {
            strings(&["node", "require"])
        } else {
            strings(&["node", "import"])
        },
        // `./x.js` naming a `./x.ts`: the specifier a TypeScript project with
        // `moduleResolution: node16` writes, where the `.js` file is not on disk
        // and its source is. The exact `.js` is tried first, so wherever Node
        // has an answer this is still Node's answer; `.ts` and `.mts` follow
        // only when it does not — `loader::probe_file`'s order, which this used
        // to get from its own probe and now gets from the resolver's aliases,
        // inside an `exports`/`imports` target as well as a plain path.
        extension_alias: if require {
            Vec::new()
        } else {
            vec![(".js".to_string(), strings(&[".js", ".ts", ".mts"]))]
        },
        // Node resolves the answer through symlinks (`--preserve-symlinks` off):
        // a pnpm tree answers with the `.pnpm` file, and two importers of one
        // package share one module instance. `module_type` is Node's
        // ESM_FILE_FORMAT (extension, else the nearest package.json `type`).
        symlinks: true,
        module_type: true,
        // A job's world is what the job was granted, not the host's NODE_PATH.
        node_path: false,
        ..ResolveOptions::default()
    }
}

/// Drop what the resolver remembers about the filesystem. Called whenever the
/// job writes (`loader::fs_changed`): a file that appeared since the last
/// answer has to be found, and one that moved must not be handed back.
pub fn clear_cache() {
    for r in [resolver(false), resolver(true)] {
        r.clear_cache();
    }
}

/// The directories a bare specifier is looked up from, in order. The resolver
/// walks each of these upwards, so the first entry covers the importer's whole
/// `node_modules` chain; the rest are this runtime's own layout, which Node
/// has no notion of.
fn roots<'a>(from: &'a Path, cwd: &'a Path, store: &'a Path) -> Vec<PathBuf> {
    vec![
        from.to_path_buf(),
        cwd.to_path_buf(),
        store.to_path_buf(),
        cwd.join(".aetox-rt").join("node-svelte"),
    ]
}

/// A bare specifier: a package name or a package subpath. `from` is the
/// importing directory (not the file).
pub fn bare(spec: &str, from: &Path, cwd: &Path, store: &Path, require: bool) -> Option<PathBuf> {
    let r = resolver(require);
    for dir in roots(from, cwd, store) {
        if let Ok(hit) = r.resolve(&dir, spec) {
            let path = hit.path().to_path_buf();
            if !require {
                mark_import_branch(&path, &dir, spec, hit.module_type());
            }
            return Some(path);
        }
    }
    None
}

/// A relative or absolute path specifier, resolved from `dir`. The entry point
/// is the same call with the job's cwd as `dir`.
pub fn path(spec: &str, dir: &Path, require: bool) -> Option<PathBuf> {
    resolver(require)
        .resolve(dir, spec)
        .ok()
        .map(|r| r.path().to_path_buf())
}

/// A `#specifier`, answered by the `imports` map of the package.json that owns
/// the importing file.
pub fn imports(spec: &str, dir: &Path) -> Option<PathBuf> {
    path(spec, dir, false)
}

/// A package that keeps `"type": "commonjs"` (or no type at all) and still
/// ships its ES module build through the `import` condition or the `module`
/// field is an ES module: the file's own syntax is the truth, and the
/// package.json `type` only decides the default entry.
///
/// The test is the difference between the two condition sets: when a `require`
/// from the same directory would have landed on a different file (or on none),
/// this file is the `import`-side answer and has to be compiled as a module.
/// When both land on the same file the package has one build, and whatever
/// `type` says about it stands.
fn mark_import_branch(path: &Path, dir: &Path, spec: &str, module_type: Option<ModuleType>) {
    if matches!(module_type, Some(ModuleType::Module)) {
        // Node's own rule already says module (.mjs, or `"type": "module"`).
        return;
    }
    match resolver(true).resolve(dir, spec) {
        Ok(other) if other.path() == path => {}
        _ => crate::loader::mark_esm(path),
    }
}
