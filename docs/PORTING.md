# Porting: what goes to Rust, what stays JavaScript

The runtime borrows from projects that solved this shape before: Deno's
`ext/napi` and `ext/node`, `oxc_resolver`, `notify`. Reading them and writing
our own version is a port, so the rule below decides *where* the ported code
lands, and the credit rule below says how it is acknowledged.

## The rule

**An algorithm or a syscall goes to Rust. A JavaScript object protocol stays
JavaScript.**

- `path.join`, `events.emit`, `stream.pipe`, `util.inspect`, `Buffer` methods are
  object protocols: every call crosses into the runtime if they live in Rust, so
  they stay in the prelude and are ported *as JavaScript*.
- The module resolver, WHATWG URL parsing, hash functions, zlib, file watching,
  HTTP/WebSocket framing are algorithms or syscalls: one call does a lot of work,
  and the work is where the cost is. Those go to Rust.
- The toolchain — package store, job runner, benchmark harness, snapshot build
  step, esbuild glue — has no JavaScript in it at all and is Rust (ADR 0005);
  esbuild itself is a sidecar binary, not code we own.

The measurement behind the rule: a job's own work is 2.5 ms while the wall for a
file is ~17 ms, and the gap is boundary crossing (process, pipe, sampler), not the
isolate. Moving pure-JS logic into Rust adds exactly that kind of crossing per
property access and makes the runtime slower, not faster.

## Where each borrow lands

| What | Source to read | Lands in |
|---|---|---|
| module resolution, `exports`/`imports` conditions | `oxc_resolver` (MIT), Node's ESM algorithm | Rust (`rust/src/resolve.rs`), crate `oxc_resolver` |
| WHATWG `URL` parsing | `url` crate (MIT/Apache) | Rust parse, JS object |
| `createHash`/`createHmac` | `ring`, `sha2`, `sha1`, `md-5` | Rust, JS wrapper |
| zlib | `flate2` | Rust, JS wrapper |
| `fs.watch` | `notify` (CC0) | Rust, JS wrapper |
| `http` upgrade, WebSocket framing | RFC 6455 read directly | Rust |
| `path`, `util`, `events`, `stream`, `buffer` | `deno_node` (MIT) | **JavaScript**, in `rust/src/js/` |
| Node-API | Deno `ext/napi`, Node's `js_native_api_v8.cc` | Rust (`rust/src/napi/`) — done |

## Credit

Anything ported from another project keeps that project's licence text in
`NOTICE` and names the file it came from in a comment at the port site. Copying
structure is a derivative work; the notice is not optional. A port that drops the
credit is a defect, not a shortcut.

## What a port must prove

A ported module is not done when it compiles or when it "seems to work". Each
one needs its own fixture that compares output with Node for the same input, and
that fixture goes in the same commit. A half-ported module that loads but answers
wrongly is worse than an explicit stub that says which call is missing — the stub
fails loudly, the half-port fails quietly.
