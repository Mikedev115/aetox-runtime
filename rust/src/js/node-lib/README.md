# `js/node-lib/` — Node's own source, unchanged

These files are Node v22.23.2's `lib/`, byte for byte (`/` in a module's name is
`-` in its file's). A stream has decades of small rules, and packages lean on all
of them; the streams here were once written by hand and passed 27 of Node's 199
`test-stream*` files.

- **Do not edit them.** What they `require` from Node's inside (`internal/errors`,
  `internal/validators`, `primordials` ...) is made in `../node/node-lib.js`, and
  that is where a difference is mended.
- `rust/src/nodecompat.rs` wraps each in a function and lists them. Nothing here
  runs until a program asks for `stream`.
- To take a newer Node: replace the files from its `lib/`, then run its
  `test-stream*` and `test-fs-*stream*` files again.
- MIT; the terms are in `NOTICE`.
