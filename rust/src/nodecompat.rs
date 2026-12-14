//! The startup script this host embeds, assembled from the files it is split
//! into — and the one place its load order is written down.
//!
//! `host::PRELUDE` is this constant: `js/prelude.js`, a `"\n;\n"` separator,
//! then the node-compat prelude, which used to be the single file
//! `js/nodecompat.js` (7,757 lines) and is now one file per module under
//! `js/node/`. The fragments are byte-range slices of that file, cut between
//! top-level statements, so in this order they concatenate to exactly it and
//! nothing about the script changed: `00-scope.js` opens the one IIFE the file
//! always had, `registrations-final.js` closes it, and every fragment shares
//! that scope (`var G`, `var N`, the function declarations across all of them).
//!
//! A fragment is not a module: it has no `require`, no exports, and on its own
//! it does not parse — it is a slice of the IIFE. Two rules keep that true:
//!
//!   * a name another fragment reads must keep loading before it reads it —
//!     the list below is the order, so insert where it has to load, and moving
//!     a fragment is moving a declaration;
//!   * adding a builtin means a new `js/node/<module>.js` plus its line here,
//!     at the point in the order its code needs (a `var` initialized from
//!     `G.__aetoxBuiltins` needs the prelude and whatever registers it first).
//!
//! The order is not cosmetic even where it looks free: `Object.defineProperty`
//! runs at load, and the property order it gives `__aetoxBuiltins` is what
//! `Object.keys` on it returns, so the registration block keeps its position
//! and its internal order too.
pub const PRELUDE: &str = concat!(
    include_str!("js/prelude.js"),
    "\n;\n",
    include_str!("js/node/00-scope.js"),
    // The rest of the `process` object, added onto the same proxy `prelude.js`
    // builds: it needs only `G` and `N`, so it loads first among the fragments
    // and every module after it sees the whole surface.
    include_str!("js/node/process-extra.js"),
    include_str!("js/node/events.js"),
    include_str!("js/node/util.js"),
    include_str!("js/node/stream.js"),
    include_str!("js/node/os.js"),
    include_str!("js/node/perf_hooks.js"),
    include_str!("js/node/readline.js"),
    include_str!("js/node/tty.js"),
    include_str!("js/node/async_hooks.js"),
    include_str!("js/node/module.js"),
    include_str!("js/node/fs.js"),
    include_str!("js/node/fs-watch.js"),
    include_str!("js/node/assert.js"),
    // The three modules with no host call in them at all: the constants table,
    // RFC 3492, and the error domain. They load after `stream` because
    // `domain` is an EventEmitter (`EE` is `stream.js`'s) and after `assert`
    // because `assert/strict` below is a view of it.
    include_str!("js/node/constants.js"),
    include_str!("js/node/punycode.js"),
    include_str!("js/node/domain.js"),
    include_str!("js/node/querystring.js"),
    include_str!("js/node/string_decoder.js"),
    include_str!("js/node/web-streams.js"),
    include_str!("js/node/web-streams-writable.js"),
    include_str!("js/node/web-streams-transform.js"),
    include_str!("js/node/blob.js"),
    include_str!("js/node/message-channel.js"),
    include_str!("js/node/net.js"),
    include_str!("js/node/dgram.js"),
    include_str!("js/node/http.js"),
    include_str!("js/node/tls.js"),
    include_str!("js/node/https.js"),
    include_str!("js/node/dns.js"),
    include_str!("js/node/child_process.js"),
    include_str!("js/node/zlib.js"),
    include_str!("js/node/diagnostics_channel.js"),
    include_str!("js/node/worker_threads.js"),
    include_str!("js/node/cluster.js"),
    include_str!("js/node/v8.js"),
    include_str!("js/node/console.js"),
    include_str!("js/node/vm.js"),
    // `repl` is a readline `Interface` plus an evaluator, so it loads after
    // both `readline.js` (line 40) and `vm.js` above, and before the
    // registration blocks that publish it.
    include_str!("js/node/repl.js"),
    include_str!("js/node/timers.js"),
    include_str!("js/node/registrations-late.js"),
    include_str!("js/node/http2.js"),
    include_str!("js/node/registrations-network.js"),
    // `node:test` registers itself (both `test` and `test/reporters`) where it
    // is defined, so it loads last of the module fragments and adds no line to
    // the registration block: it needs only what every fragment has by then,
    // and the assert module, whose methods `t.assert` counts.
    include_str!("js/node/test.js"),
    // The builtin sub-paths (`assert/strict`, `path/posix`, `path/win32`,
    // `dns/promises`, `readline/promises`) are views of modules registered
    // above, so they load last of all, just before the block that closes the
    // IIFE.
    // The inspector client: it registers `inspector` and `inspector/promises`
    // itself, needs nothing but `G`, and throws from every member that would
    // need a V8 inspector session this host does not run.
    include_str!("js/node/inspector.js"),
    include_str!("js/node/subpaths.js"),
    // The names Node exports that this runtime had not, each backed by the
    // thing above that already does the work. It loads after `subpaths.js`
    // (it reads `readline/promises`) and before `registrations-final.js`, whose
    // assignments only publish objects this one has already completed.
    include_str!("js/node/surface-gap.js"),
    // The remainder of the same job: the names the fixed conformance metric
    // still reported missing, each patched onto the module object it belongs to
    // from outside that module's own file. It loads after `surface-gap.js`
    // because it reads what that one publishes (`fs`, `url`, `buffer`) and
    // before `registrations-final.js` for the same reason it does.
    include_str!("js/node/surface-gap-2.js"),
    include_str!("js/node/registrations-final.js"),
);

/// `src` with every character above U+00FF written as a `\uXXXX` escape (two,
/// for one outside the BMP).
///
/// V8 stores a script's source in the narrowest form that holds every
/// character, so one em dash in a comment turns the whole prelude into a
/// two-byte string: 714 KB of text became 1.4 MB in the startup snapshot and in
/// every isolate restored from it. An escape means the same thing in a string,
/// template, regular expression, identifier or comment, and keeps the text one
/// byte per character. The only reader who could tell is `Function.prototype
/// .toString` on a prelude function, which shows the escape instead.
pub fn latin1_js(src: &str) -> std::borrow::Cow<'_, str> {
    if src.chars().all(|c| (c as u32) <= 0xFF) {
        return std::borrow::Cow::Borrowed(src);
    }
    let mut out = String::with_capacity(src.len() + 64);
    let mut units = [0u16; 2];
    for c in src.chars() {
        if (c as u32) <= 0xFF {
            out.push(c);
        } else {
            for u in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{:04x}", u));
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_js_leaves_latin1_alone() {
        let s = "var a = 'caf\u{e9}'; // \u{ff}";
        assert!(matches!(latin1_js(s), std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn latin1_js_escapes_bmp_and_astral() {
        assert_eq!(latin1_js("a \u{2014} b"), "a \\u2014 b");
        assert_eq!(latin1_js("'\u{1F600}'"), "'\\ud83d\\ude00'");
    }

    #[test]
    fn prelude_is_latin1_once_escaped() {
        assert!(latin1_js(PRELUDE).chars().all(|c| (c as u32) <= 0xFF));
    }
}
