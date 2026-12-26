# ADR 0006 — Python, Rust and Go are lanes around their own engines

- Status: accepted. The three lanes exist, on Windows and Linux; C and C++ is a prototype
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
4. **Order:** by the time agents lose. 65,289 shell calls on this computer, 3 Sep to
   25 Dec 2026: Go 29%, JavaScript tests and checks 16%, Python 14%, Rust 1%.

## The Python lane

- **A fresh process per job, started before the job.** It imports what
  `--preload` names, says it is ready and waits. One process and one container
  serve one job, so nothing is left over for the next one, its TEMP included.
- **A home of our own, on Windows.** The interpreter's standard library, and each package a
  job imports, are copied once into the user cache. The imports are read from the
  code; a package brings what it needs and, since v0.4.2, its small extras; `--with` is for
  any other the code does not name. The container gets
  read access to that copy. The person's own Python is never touched: giving
  access there would rewrite the ACL of every file below it (58,503 files in
  `site-packages` on the owner's machine).
- **On Windows:** AppContainer without a capability of Windows (no network, no
  files but the grants; those hang on a capability of our own, so one ACL change
  serves every job of a session) and a job object (memory, number of processes, and everything dies
  with the parent).
- **On Linux:** bubblewrap. The root is empty but for `/usr`, a few files of `/etc`, the
  interpreter and its packages, all read-only, and the grants; the packages stay
  read-only inside a granted project too. The job's own files are in memory and end
  with it. User, process, network, IPC and host-name namespaces are its own; the job is
  process 1, so all it started ends with it. A seccomp filter covers what namespaces do
  not: AF_VSOCK (a socket of it was made in an empty network namespace here, and leads
  to the host of a virtual machine), keyrings, new namespaces, io_uring, ptrace.
  Nothing is copied, but bytecode is made for the standard library and the packages
  that are used, outside the sandbox, because a job cannot write it: numpy without
  it takes 211 ms to import, with it 45.
- **The memory cap is a refusal, not a kill.** The job object refuses the
  allocation and Python raises `MemoryError`; the watchdog of the JavaScript
  host kills instead. The cap counts committed memory, not resident memory.
  On Linux it is RLIMIT_DATA, for each process; shared memory, and the processes of
  a job together, are looked at every 50 ms and past the cap the job is killed (`memory`). So is one with more
  processes than it was given (`processes`), except that with one, the default, a
  second cannot start. Files in `/tmp` and `/dev/shm` have the same cap, each.
- **OpenBLAS gets four threads,** since v0.4.2, unless `--allow-env=OPENBLAS_NUM_THREADS` brings the
  person's own number. numpy and scipy each commit memory for every thread: a small
  test with both took 1,190 MB with 16, over the default cap, and 381 with four. A product of two 3000×3000
  matrices takes 297 ms in place of 247.
- A small file of Python (`rust/src/py/boot.py`) is ours, as the prelude is ours
  in JavaScript. ADR 0005 is about the machinery, which stays Rust.

## Consequences

- A waiting process costs memory, and its imports cost CPU whether or not a job
  comes. The pool holds one unless told otherwise.
- A parent that is killed leaves a scratch folder and a container profile, which
  the next lane clears, and an ACE on each `--allow-fs` folder, which stays. The
  ACE names a capability only that parent handed out, so it opens nothing.
- Linux needs bubblewrap, user namespaces and Linux 5.3, on x86-64 or ARM64. Where one
  is missing the lane refuses with the reason. macOS answers `unimplemented`. The ARM64
  numbers of the filter come from the kernel's table; nobody has run it there.
- `docs/SPEC.md` no longer describes a JavaScript-only runtime. If the Python
  lane does not earn its place, this ADR is withdrawn and the scope goes back.

## The Go lane

- The compiler, linker and vet run on half the logical cores and with a larger
  garbage limit, through `-toolexec`, so that a test or a program never sees it.
- `go test -run X` of a big package gets an `-overlay` that leaves out the test
  files X does not reach, found by parsing them. `go vet` checks the types of the
  whole package beside it. When either finds something, an ordinary `go test`
  runs and says it. Files with an `init`, a `TestMain`, a variable that calls
  something, or a method on a type of the package always stay.
- What `go` would link again is kept, and `go build -o` decides whether it is
  still right.

## The Rust lane

- cargo calls this binary in place of rustc. Crates of the registry or of a git
  checkout are kept under a key of everything rustc reads; the person's own crates
  are not. A crate that asks for `OUT_DIR` other than to include source from it
  is compiled as ever.
- On Windows a program that is not optimised is linked by the LLD of the person's own
  Rust, and by their linker where LLD fails or they chose one.

## The C and C++ lane

Added on 26 Dec 2026, a prototype: cmake with GCC. MSVC, Clang and C# are not in it.

- cmake writes this binary in front of the compiler and the linker, in the build folder's own cache. So
  whoever builds there, by whatever command, goes through it.
- An object is kept under a key of the compiler, the arguments and the source, with the list of the files
  GCC says it read. A project's files count by their text, the others by size and time. A header that would now be found
  before one of those, or that `__has_include` would now find, is a miss.
- GCC writes the folder into the debug information. It is told to write a stand-in that is longer than any folder, and
  each checkout gets its own path in that place (DWARF 5 keeps those strings in a table, so
  nothing moves). ccache leaves the choice: no hit in another folder, or a debugger that opens the wrong one.
- An `assert` puts the folder into the program, and with it the length of the string. Of such an object the text for the
  assembler is kept; another folder gets it with its own path, assembled again.
- `sizeof(__FILE__)` leaves no trace of the folder, and still makes another program in another folder. So where the project's
  files speak of `__FILE__`, the first other folder that asks has the source preprocessed: every path in
  that text must be one that `assert` prints. If not, as with Abseil's log macro, the object serves its own
  folder. Not noticed: a macro of an installed library, other than `assert`, that only counts the letters.
- The head of a source, its leading `#include` lines, is precompiled when the source comes a second time with
  another text. It is used only after two proofs on the version before: the same object to the byte, and the same
  macros at the end. So a header that says something else each time it is read is out. The source itself is not touched.
- What it cannot be sure of goes to GCC as it came: modules, coverage, LTO, `.incbin`, `__TIME__`, a precompiled header of the
  project.

## What it measured

`docs/reports/2026-12-25-lanes.md`, and `2026-12-26-cmake-lane.md` for C and C++. The 0.2 ms of the first table left out the end
of the process, which a job in a fresh process has to wait for; it is 9.
