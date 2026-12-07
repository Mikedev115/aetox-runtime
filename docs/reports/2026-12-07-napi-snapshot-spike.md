# N-API and startup snapshot — the two questions step 1 had to answer

date: 2026-12-07 · machine: MIKEDEV (Windows 11, MSVC 14.51) · `rust/examples/spike.rs`
· v8 crate 158.0.0 (V8 15.8) · rollup addon
`@rollup/rollup-win32-x64-msvc` 2.59 MB from the frontend's `node_modules`

## Question 1 — can a host that is not `node.exe` load rollup's Windows addon?

Yes, on this addon, for a reason that is checkable before writing a line of
N-API:

    objdump -p rollup.win32-x64-msvc.node | grep 'DLL Name'
      ADVAPI32, KERNEL32, api-ms-win-core-synch-l1-2-0, bcryptprimitives, ntdll

No `node.exe`, and no `napi_*` import at all — only `napi_register_module_v1`
in the **export** table. That is `napi-sys`'s `dyn-symbols` feature, which its
`Cargo.toml` sets as the default and which `crates/sys/src/lib.rs` forces on
`target_env = "msvc"` regardless of features: the addon looks every `napi_*`
symbol up in the host process at run time instead of importing it from
`node.exe`.

Measured in our own host (no `napi_*` symbol exported yet):

| what | number |
|---|---|
| `LoadLibraryExW` of the addon | 1.06 – 5.12 ms (cold / warm) |
| `GetProcAddress("napi_register_module_v1")` | found, non-null |

What this does **not** prove: calling the register function. The addon resolves
`napi_*` from the host, and today the host exports none, so the call lands in
`napi-sys`'s "symbol not loaded" path. That is step 3's job, and step 7's
export table is what makes it real.

An addon built with node-gyp (not napi-rs) on Windows imports `node.exe`
through the delay-load hook, which resolves to the current process — same
conclusion. An addon that links `node.exe` *directly* cannot load in any host
that is not literally `node.exe`; Deno detects that case and errors by name
(`ext/napi/lib.rs`, denoland/deno#25956). We answer the same way.

## Question 2 — does a context snapshot carry the bridge?

Yes, with one non-obvious door. Built with `v8::Isolate::snapshot_creator`,
one `v8::Function` callback listed in `v8::ExternalReference`, a script that
reads it, then `set_default_context` and `create_blob`:

| what | number |
|---|---|
| `snapshot_creator` isolate | 1.37 – 2.26 ms |
| blob | **431 856 bytes in 8.78 – 9.33 ms**, `can_be_rehashed() = true` |
| isolate created from the blob | 0.96 – 1.13 ms (a plain isolate is 0.9 – 1.1 ms, `docs/RUN-02.md:75`) |
| context + read through it | **0.42 ms** — this is what replaces the 1.1–1.2 ms prelude run |

The blob above is a 40-character script, not the prelude: the real number comes
in step 10 with `prelude.js` + `nodecompat.js` behind it.

The door: after `Isolate::new(CreateParams::default().snapshot_blob(blob))`,
`v8::Context::from_snapshot(scope, 0 | 1)` returns **None** for a blob built
with `set_default_context`, and `v8::Context::new(scope, Default::default())`
returns the snapshotted context with its globals and callable bridge
(`__spikeTotal:answer = 43:42`). `from_snapshot` is for the *extra* contexts
(`add_context`), not the default one (`v8-158.0.0/src/context.rs:572-579`).

## Three traps, all hit while writing the spike

1. **A `v8::Global<Context>` alive at `create_blob` is fatal** — "handle not
   serialized: NativeContext", then `CheckGlobalAndEternalHandles failed` and
   `exit 0x80000003`. The context handed to `set_default_context` must be the
   only reference left; drop the Global first.
2. **`add_context` alone does not satisfy `create_blob`** —
   `Check failed: contexts_[kDefaultContextIndex].handle_location != nullptr`.
   The default context slot has to be filled by `set_default_context`.
3. **The Windows build is not the default toolchain.** `cargo` on this machine
   is `x86_64-pc-windows-gnu`; the project builds with
   `cargo +stable-x86_64-pc-windows-msvc` inside the VS dev shell and
   `CARGO_TARGET_DIR` on C: (`verify/build-windows.ps1:14-23`). Built with the
   GNU toolchain, the v8 build script tries to fetch a GNU prebuilt that is not
   cached and fails with "no downloader (deno, python, curl) could fetch".
