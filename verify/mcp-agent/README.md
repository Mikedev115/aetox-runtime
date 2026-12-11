# verify/mcp-agent/ — the MCP surface's fixtures and its Node half

`verify/mcp-agent.ps1` is the gate; everything here is either a job it runs or
the driver it runs them through. Read the gate's header first: it says what each
line measures and why that target.

| file | what it is |
|---|---|
| `session.mjs` | the Node half: the SDK client, five modes (`session`, `sessions`, `audit`, `kill`, `baseline`), per-call timings, the pid file the RSS sampler reads and the result file it reads afterwards |
| `jobs/hello.mjs` | the smallest job: `console.log(1+1)`. M1's 200 calls and its 30-process baseline, and M3's ten sessions |
| `jobs/zod-call.mjs` | imports `zod` and parses once — M2 |
| `jobs/zod-import.mjs` | imports `zod` and touches one export — M2's control, so a miss cannot be blamed on the fixture |
| `jobs/spin.mjs` | `while (true) {}` — M7 |
| `jobs/replay-pass.mjs` | argv, a v4 UUID, `Math.random()`, `Date.now()` — M6's pass case |
| `jobs/replay-fail.mjs` | throws inside a function, so `job.error` carries a `loc` — M6's fail case |

## Why the driver lives where it runs

`session.mjs` imports `@modelcontextprotocol/sdk`, and a bare import resolves
from the file's own directory upwards. The gate therefore copies it (and the two
`zod` jobs) into `.aetox-rt/ai-proj/.mcp-agent-run/`, whose parent holds the
project's `node_modules`, and passes every other job an explicit `cwd`.

## Two things this folder learned the hard way

- Node keeps an appended file open in a way Windows will not let another process
  read, so the driver writes the pid and the results **whole and closed**
  (`writeFileSync`), never appended. The gate's sampler reads those, not a log.
- `String.LastIndexOf` with a one-character string mis-binds in PowerShell 7.4
  here and returns the string length, so the gate counts complete lines from a
  `-split` instead of an index.
