# F18 — the harness's own components, node vs aetox-rt

date: 2026-12-07
machine: Linux 6.18.33.2-microsoft-standard-WSL2 x86_64, 16 cores
node: v22.22.1 (`.tools/node`), svelte 5.57.3 from the harness frontend
aetox-rt: 0.1.0, protocol 0

`verify/harness-svelte.sh` preprocesses every `.svelte` of
`desktop/frontend/src` once on node (svelte-preprocess, the harness's own
config) and then compiles the same preprocessed bytes on node and on aetox-rt,
comparing the printed modules byte for byte. The golden is
`fixtures/harness-svelte/golden.txt`: 285 lines of `<path> <bytes> <sha256>`,
then `files 285` and a digest of the whole node run.

## Result

**284 of 285 identical.** The first (and only) difference is
`lib/ModelWaitStatus.svelte`: 18,779 bytes on both sides, first differing byte
6,556.

## What the difference is

A comment that sits between `switch (x) {` and the first `case` is printed
before the `case` keyword on node, and after it on aetox-rt:

    node:       switch ($$props.wait.state) {
                    // The kind of the latest progress names …
                    case 'waiting':

    aetox-rt:   switch ($$props.wait.state) {
                    case // The kind of the latest progress names …
                    'waiting':

The compiled module is semantically the same; the bytes are not.

## The smallest repro

14 lines, no markup, ASCII only — `.aetox-rt/tmp/mini.svelte` in the run that
found it:

    <script>
      let { state } = $props();
      const title = $derived.by(() => {
        switch (state) {
          // first comment
          // second comment
          case "a":
            return "A";
          default:
            return "B";
        }
      });
    </script>
    <p>{title}</p>

Variants tested in one run: two comments before the first `case` (differs), one
comment (differs), a blank line between comment and `case` (differs), a comment
inside the `case` body (identical). So the trigger is a comment that precedes
the first `case` keyword.

## What it is not (each checked, not assumed)

- **Not the decoding.** `readFileSync(path, 'utf8')` returns the same string on
  both runtimes for the harness file: length 9,636 and the `·` at offset 5,143
  the same (`writeFileSync`/`readFileSync` round trip compared).
- **Not the parser.** `parse(source, { modern: true })` produces byte-identical
  `ast.comments` (starts 100 and 123, same `loc`) and the same fragment keys on
  both runtimes.
- **Not the svelte version.** `import { VERSION }` is 5.57.3 on both; the
  runtime loads the compiler from the harness's `node_modules` (a permission
  denial in a run without that grant names the exact path).
- **Not the esrap version.** node with the harness's esrap 2.2.13 and node with
  the store's esrap 2.4.2 produce the same bytes for the repro.
- **Not module resolution or the store.** Running the same job from a cwd with
  no package store gives the same difference.
- **Not the build's TS strip.** Both runtimes compile the same preprocessed
  files, so the stripper is out of the comparison by construction (`verify/harness-svelte.sh`).

## Where it is now

The remaining suspect is a V8-version-dependent branch inside esrap's comment
printing (`write_keyword` / `flush_comments_until`), which is where the next
attempt should start. Instrumenting a writable copy of esrap 2.2.13
(`/home/mikedev/esrap242`) to log `node.loc` at the `case` keyword did not print
under node — the loaded esrap was not the patched file, and that is the first
thing to fix in the next session.

## What this means for R1

`docs/SPEC.md:95` asks that every `.svelte` file in the harness compiles
byte-identical to Node. At 284/285 that line is **not met**. F18 is a Wave B
line in `verify/check.sh` and records the number on every run; it stays red
until this or the comparison's definition changes.
