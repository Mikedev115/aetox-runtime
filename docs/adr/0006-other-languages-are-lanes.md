# ADR 0006 — Python, Rust and Go are lanes around their own engines

- Status: accepted for a prototype of the Python lane; Rust and Go wait for it
- Date: 2026-12-25
- Deciders: mike (that the runtime takes these languages, and what each must gain);
  main assistant (the shape)
- Amends: `docs/SPEC.md` §1 and §2, which spoke of JavaScript only

## Context

An agent does not write only JavaScript. The owner asked for three things:
Python that loads faster, Rust that builds faster, Go that uses less CPU.

Measured on the owner's machine, 25 Dec 2026, medians, with other work running:

| | as it is | with a layer around it |
|---|---|---|
| Python, `import numpy` and one line | 692 ms | 0.2 ms, in a process that had imported it before the job came |
| Rust, first build of a small serde + regex project | 22.9 s | 1.8 s, dependencies in a shared target directory |
| Rust, rebuild after an edit | 1.23 s | 0.96 s, `lld` and no debug info |
| Go, `go run` of unchanged code | 781 ms CPU | 16 ms CPU, the built binary started directly |
| Go, a program busy with garbage | 1,016 ms CPU | no gain: `GOGC=400` 1,188, `GOGC=off` 1,297 |

So the time is in starting and in building, not in the engines, and no setting
of ours makes a Go program itself use less CPU.

## Decision

1. **No engine of ours.** CPython, cargo and go do the work. A Python written
   again would lose numpy and every other C extension, which is most of the
   reason to run Python.
2. **A language is a lane:** it starts the engine, holds it to the job's limits
   and answers in the job events of protocol v0 (`docs/RUN-01.md` §4).
3. **The boundary is the OS**, not the language. Nothing inside CPython can hold
   code back that a model wrote. Where there is no boundary the lane refuses by
   name; it never runs the job unconfined.
4. **Order:** Python, then Rust, then Go.

## The Python lane

- **A fresh process per job, started before the job.** It imports what
  `--preload` names, says it is ready and waits. One process and one container
  serve one job, so nothing is left over for the next one, its TEMP included.
- **A home of our own.** The interpreter's standard library and the packages
  that `--with` names are copied once into the user cache. The container gets
  read access to that copy. The person's own Python is never touched: giving
  access there would rewrite the ACL of every file below it (58,503 files in
  `site-packages` on the owner's machine).
- **Windows first:** AppContainer without a capability of Windows (no network, no
  files but the grants; those hang on a capability of our own, so one ACL change
  serves every job of a session) and a job object (memory, number of processes, and everything dies
  with the parent).
- **The memory cap is a refusal, not a kill.** The job object refuses the
  allocation and Python raises `MemoryError`; the watchdog of the JavaScript
  host kills instead. The cap counts committed memory, not resident memory.
- A small file of Python (`rust/src/py/boot.py`) is ours, as the prelude is ours
  in JavaScript. ADR 0005 is about the machinery, which stays Rust.

## Consequences

- A waiting process costs memory, and its imports cost CPU whether or not a job
  comes. The pool holds one unless told otherwise.
- A parent that is killed leaves a scratch folder and a container profile, which
  the next lane clears, and an ACE on each `--allow-fs` folder, which stays. The
  ACE names a capability only that parent handed out, so it opens nothing.
- Linux needs the same lane over bubblewrap before this can ship; until then
  the verb answers `unimplemented` there.
- `docs/SPEC.md` no longer describes a JavaScript-only runtime. If the Python
  lane does not earn its place, this ADR is withdrawn and the scope goes back.

## What the prototype measured

`node verify/bench/py-lane.mjs --rounds=11`, 25 Dec 2026, Windows 11, Python
3.13.15, on a busy machine (free memory was 1 to 2 GB). One job: import numpy,
sum ten numbers. Medians, the fastest round in brackets:

| | |
|---|---|
| session, 1.2 s between two jobs | **8.1 ms** (6.6) |
| session, jobs one after the other | 708 ms (323) |
| the person's own `python -I -c`, no boundary | 422 ms (297) |
| `aetox-rt py -c`, one program | 1,654 ms (874) |
| memory of the waiting interpreter with numpy | 26 MB resident, 499 MB committed |

The 0.2 ms of the first table left out the end of the process, which a job in a
fresh process has to wait for.

- The gain is there when the agent pauses between two calls. Without a pause a
  job waits for its own imports, and `--pool` only moves that point.
- One program is slower than plain Python: it starts an interpreter twice, once
  to ask which packages there are. Remembering that answer is open.
- numpy commits about 500 MB for its threads, so `--max-memory` much below 1 GB
  can stop it from being imported.

`verify/python-lane.mjs` holds the boundary: 18 cases, each refusal with a control.
