# fixtures/sandbox/

What `verify/sandbox.sh` runs, and what each file is for. Nothing here is data: the gate builds its
own tree in `mktemp -d` (ext4, where `chmod 600` means what it says; `/mnt/d` ignores modes, and a
"0600 file" there would be 0777 and prove nothing).

| file | run as | proves |
|---|---|---|
| `read-secret.sh <path>` | inside, then outside | the same reader, the same file: refused in the sandbox (`S1-a`), printed outside (`S1-b`). The gate keeps the kernel's own line, because "No such file or directory" and "Permission denied" are different claims |
| `write-outside.sh <path>` | inside, on a read-only bind | a write outside the granted root fails **and** the host file is unchanged afterwards (`S1-c`) |
| `write-inside.sh <path>` | inside, on a writable bind | the granted root is the disk: the write succeeds, reads back, and is on the host after the run (`S1-d`) |
| `child-read.mjs read\|write <path>` | a job (`--allow-run=sh`, `--allow-fs=<grant>`) spawns `/bin/sh` | a job's child process runs in the rebuilt root built from the job's own grants: outside the grant it gets `No such file or directory` (`S2-a`), the control with `AETOX_SANDBOX_CHILDREN=0` prints the secret and one unconfined line (`S2-b`), and inside the grant it reads and writes (`S2-c`) |

The symlink case (`S1-e`) uses `read-secret.sh` on a link the gate creates inside the granted root.
It must fail for the same reason `S1-a` does: the sandbox resolves the link inside its own root,
where the target's path does not exist. A bind root contains links by containing their targets — it
never refuses to walk one.

## The uid question

The gate runs every in-sandbox case as `--unshare-user --uid 65534 --gid 65534`. That keeps the
sandbox out of the caller's credentials on the host side, but it does **not** give the sandbox a
second identity: bubblewrap's user namespace maps exactly one uid, the caller's, so a file the caller
owns is owned by the sandbox's uid too. A 0600 file bound into the sandbox therefore reads, which is
the `FINDING S1-a2` line the gate prints. The refusal `S1-a` measures is absence from the rebuilt
root, not a DAC decision; the gate says which one it saw rather than letting a reader assume the
stronger claim.
