# Building and checking

WSL is the reference build. Windows builds natively with the MSVC toolchain:
Visual Studio Build Tools with the C++ workload, and
`rustup toolchain install stable-x86_64-pc-windows-msvc`.

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && cargo build --release'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && target/release/aetox-rt --make-snapshot rust/assets/prelude.snapshot'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && cargo build --release --features embedded-snapshot && cp target/release/aetox-rt bin/aetox-rt'

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && ./bin/aetox-rt run fixtures/ts/hello.ts'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && ./bin/aetox-rt test --timeout=1s fixtures/isolation/'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && ./bin/aetox-rt fetch && ./bin/aetox-rt test fixtures/pkg/'

The judge is one command:

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && bash verify/check.sh'

On Windows:

    pwsh -File verify/build-windows.ps1
    pwsh -File verify/windows.ps1
    .\bin\aetox-rt.exe run fixtures\ts\hello.ts

`build-windows.ps1` keeps `CARGO_TARGET_DIR` on C: on purpose: the `v8` crate's
build script symlinks `gn_root` into the target dir when that dir and the cargo
registry sit on different drives, and a Windows session that is not elevated may not
create symlinks ([RUN-01](RUN-01.md) §1).

The build has two passes. The first binary writes the startup snapshot of the runtime's own
JavaScript, and the second compiles it in. Make the snapshot again after a change in `rust/src/js`.

## The gates

| command | what it checks |
|---|---|
| `bash verify/check.sh` | F1 to F20 on Linux, against Node where both can run |
| `pwsh -File verify/windows.ps1` | the same lines on Windows, and F23 to F32 |
| `node verify/python-lane.mjs` | Python: the sandbox, the limits, sessions |
| `node verify/go-lane.mjs` | `aetox-rt go` answers as `go` does |
| `node verify/cargo-lane.mjs` | `aetox-rt cargo` answers as `cargo` does |
| `node verify/cmake-lane.mjs` | `aetox-rt cmake` answers as `cmake` with GCC does; needs cmake, ninja and g++ |
| `node verify/sandbox-lanes.mjs` | the sandbox around Node, go and cargo, and the fallback to Node |
| `node verify/mcp-session.mjs` | what an MCP session promises an agent |

Each takes the path of an `aetox-rt` as its argument, except the first two, which use `bin/`.
What the last release showed is at the end of [its notes](releases/v0.4.6.md).

## A release

1. Raise the version in `rust/Cargo.toml`, `Cargo.lock` and the places `git grep` finds, and write
   `docs/releases/vX.Y.Z.md`: a release without notes does not ship.
2. Push the tag `vX.Y.Z`. `.github/workflows/release.yml` builds the archives, attaches them, and starts
   `npm.yml`, which publishes the same binaries to npm and installs them on both systems to see that
   they run.
3. If npm failed, `gh workflow run npm.yml -f version=X.Y.Z` does that part again. There is no token to
   keep: npm trusts that one file of this repository (`npm trust list aetox-runtime`).
4. The page at <https://mikedev115.github.io/aetox-runtime/> is `site/`, with the version of
   `rust/Cargo.toml`. A push to `main` publishes it.

## The layout

    rust/src/           aetox-rt: V8 host, loader, TypeScript transform, Node surface, permissions
    rust/src/cli/       the commands: run, test, build, dev, check, py, go, cargo, cmake, mcp, install
    rust/src/js/        the runtime's own JavaScript
    rust/src/py, go/    the small files of Python and Go that the lanes use
    tools/              benchmark and N-API symbol tools
    fixtures/           what the gates run
    verify/             the gates and the benches
    packaging/          npm packages, the Linux desktop entry
    site/               the landing page
    docs/               start at docs/README.md

## Icons

Where each platform keeps the icon and the display name:

| platform | what carries it |
|---|---|
| Windows | inside `aetox-rt.exe`: Explorer, Task Manager and the file's Properties read the icon and `Aetox Runtime` out of the exe |
| Linux | `./install.sh` puts `share/applications/aetox-runtime.desktop` and the `hicolor` icons under `$PREFIX`, which is what the app menu and the dock draw; a bare ELF carries no icon |

Both draw the same mark: `docs/assets/mark.svg`, rendered into the `.ico` and the
hicolor tree by `scripts/make-icons.ps1`. Up to 32 px it is `docs/assets/mark-small.svg`, the
same letter solid.
