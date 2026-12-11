# S3 — can an unelevated AppContainer boundary be reached on this machine?

2026-12-11 · branch `overnight/integration` · a 45-minute SPIKE · **nothing here is a sandbox**

The owner's decision for tonight is no elevated setup and no UAC prompt. `docs/ARENA.md` §4 and
`docs/SPEC.md`:101 carry the honest state: there is no OS sandbox on Windows, a grant is a
guardrail and not a boundary, and the A1 finish line — "a model-written script cannot reach fs/net
it was not granted — shown at the OS level" — is not met. This note asks one narrower question than
A1 does: **is the unelevated AppContainer boundary reachable at all, on this machine, without
elevation?** It answers that one question and claims nothing past it.

No runtime code was changed. The probe scripts lived in `.aetox-rt/tmp/spike/` (git-ignored, not
committed); the P/Invoke signatures needed to repeat them are inline below.

## 1. Sources read

| source | what it says |
|---|---|
| [OpenAI — Building a safe, effective sandbox to enable Codex on Windows](https://openai.com/index/building-codex-windows-sandbox/) | AppContainer is "the native Windows sandbox, a capability-based isolation model built for apps that know, up front, exactly what they need to access". Rejected for Codex: it "drives open-ended developer workflows: shells, Git, Python, package managers, build tools", which made AppContainer "strong isolation, but for a much narrower class of workloads than 'let an agent operate like a developer'." The design that shipped is a **write-restricted token** whose restricted SID list holds Everyone, the current session SID and a `sandbox-write` **synthetic SID**; a write needs both ordinary user access and `sandbox-write` access. Windows Sandbox was also rejected (wrong shape, and "isn't even available on Windows Home SKUs"), and Mandatory Integrity Control too. |
| [AppContainer isolation](https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation) | "Isolation is the primary goal of an AppContainer execution environment." Enumerates credential, device, file, network, process and window isolation, and the promise behind them: "Even if vulnerability in an app is exploited, the app cannot access resources beyond what is granted to the AppContainer." |
| [Launch an AppContainer](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer) | The recipe: derive the Package SID from a name (moniker), create the profile so the container has somewhere to write, then pass `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` through `UpdateProcThreadAttribute` to `CreateProcess` with `EXTENDED_STARTUPINFO_PRESENT`. Defines LPAC as "a type of AppContainer that is more isolated than a regular AppContainer. It requires explicit capability declarations to access resources that are accessible to AppContainers", and shows LPAC adding a second attribute, `PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY` set to `PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`. Also states `TEMP`/`TMP`/`LOCALAPPDATA` are rerouted into the profile. |
| [CreateAppContainerProfile](https://learn.microsoft.com/en-us/windows/win32/api/userenv/nf-userenv-createappcontainerprofile) | "Creates a per-user, per-app profile for an AppContainer." "The function creates a profile for the current user. To create a profile on behalf of another user, you must impersonate that user." Name ≤ 64 chars matching `[-_. A-Za-z0-9]+`. **The page states no elevation requirement** — and none appears in its Requirements table (Windows 8 / Server 2012, `userenv.h`, `Userenv.lib`). |
| [DeriveAppContainerSidFromAppContainerName](https://learn.microsoft.com/en-us/windows/win32/api/userenv/nf-userenv-deriveappcontainersidfromappcontainername) | "Gets the SID of the specified profile"; the returned buffer "must be freed using the `FreeSid` function"; only documented failure is `E_INVALIDARG`. This is the call that makes the SID recoverable for an existing profile without storing it. |
| [Why would CreateAppContainerProfile fail with E_ACCESSDENIED?](https://learn.microsoft.com/en-us/answers/questions/976501/why-would-createappcontainerprofile-fail-with-e-ac) | The only "does this need elevation" note found: "One reason why CreateAppContainerProfile could fail with E_ACCESSDENIED is if it was called from a low-integrity process." **Read as a search snippet only — the page itself was not opened.** It is a community answer, not documentation. Experiment (a) below does not reproduce it from a Medium-integrity process. |

## 2. Experiments on this machine

Environment, recorded before anything ran:

```
mikedev\phrms
Mandatory Label\Medium Mandatory Level                 Label            S-1-16-8192
BUILTIN\Administrators                                 Alias            S-1-5-32-544
                                                       Group used for deny only
False                                                    (IsInRole(Administrator))
Microsoft Windows 11 Home Single Language
10.0.26300
```

Medium integrity, the Administrators group present but **deny-only** — the standard UAC-filtered
token. Not elevated, and **no UAC prompt was raised at any point in this spike.**

### (a) Can an AppContainer profile be created unelevated?

Command (pwsh 7.7.1, the script in `.aetox-rt/tmp/spike/ac.ps1`):

```powershell
# P/Invoke
[DllImport("userenv.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
public static extern int CreateAppContainerProfile(string name, string displayName,
    string description, IntPtr pCapabilities, uint dwCapabilityCount, out IntPtr ppSid);

[AC]::CreateAppContainerProfile('Aetox.Spike.S3', 'Aetox S3 spike', 'S3 unelevated spike',
                                [IntPtr]::Zero, 0, [ref]$sid)
```

Output, verbatim:

```
CreateAppContainerProfile -> hr=0x00000000 (0)
AppContainer SID  = S-1-15-2-3474344596-1361774275-169937050-1715369765-655753896-4292765343-1302149271-2318857564-480175420-879512859-1952137761
Path              = C:\Users\phrms\AppData\Local\Packages\8wekyb3d8bbwe
```

**Means:** a per-user AppContainer profile **is created without elevation**, `S_OK`, and the
resulting Package SID is the `S-1-15-2-…` family. The `Path` line was a guess of mine and is wrong;
the real folder is the next observation.

The profile did not land where the doc's example implies. Where it actually went:

```
C:\Users\phrms\AppData\Local\Packages\Microsoft.PowerShell_8wekyb3d8bbwe\AC\#!aetox.spike.s3
AC profile dir exists = True
```

**Means:** the folder was created under the **calling process's own package family**
(`Microsoft.PowerShell_8wekyb3d8bbwe` — the pwsh on this machine is an MSIX/Store package), in an
`AC\#!<lowercased name>` subfolder. So the profile's location depends on who calls the API, which
matters for anything that needs to find it later. `GetAppContainerFolderPath` is the supported way
to ask; I did not call it (see §4).

Deletion, same token, at the end of the spike:

```
DeleteAppContainerProfile -> hr=0x00000000
profile dir remains = False
```

**Means:** creation *and* removal are both unelevated. The machine was left as it was found.

### (b) Can a process be launched in that profile unelevated?

First attempt failed, and the failure was **mine, not the boundary's** — recorded because it is the
trap worth avoiding:

```
control: no AC, cwd=System32                   ok=False lastError=3    The system cannot find the path specified.
AC: cwd=System32, app=null                     ok=False lastError=3    The system cannot find the path specified.
AC: cwd=System32, app=full                     ok=True  lastError=0    The operation completed successfully.
hi
AC: cwd=null, app=full                         ok=False lastError=123  The filename, directory name, or volume label syntax is incorrect.
AC: cwd=ProfileDir, app=full                   ok=True  lastError=0    The operation completed successfully.
hi
```

That matrix is from `.aetox-rt/tmp/spike/ac-matrix.ps1`; the lone `hi` under each successful row is
the child's own output, inherited through the parent's std handles. The first two rows pass
`lpApplicationName = NULL` and rely on `CreateProcess` parsing the quoted command line; the **control
row has no AppContainer at all and fails the same way**, which is how the harness bug was told apart
from a sandbox denial — `ok=True` needs `lpApplicationName` set to the full path. `cwd = NULL` is
also rejected (123). `cwd` *inside* the profile folder is not required: `C:\Windows\System32` works.

**Means:** yes — `CreateProcess` with `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` (0x00020009),
`EXTENDED_STARTUPINFO_PRESENT` (0x00080000) and a zero-capability `SECURITY_CAPABILITIES` returns
`ok=True` at Medium integrity with a deny-only Administrators group. **Launching into the container
is unelevated too.**

### (c) What does the container actually fail at?

Same launch, `cmd.exe /c` with the three probes, verbatim and abridged only in the middle of the
group table (every line shown is as printed):

```
CreateProcess -> ok=True, lastError=0 (The operation completed successfully.), pid=212556

USER INFORMATION
----------------
User Name     SID
============= ============================================
mikedev\phrms S-1-5-21-31937111-3079920458-1200893187-1001

GROUP INFORMATION
-----------------
Group Name                                             Type             SID            Attributes
====================================================== ================ ============== ===============================
Mandatory Label\Low Mandatory Level                    Label            S-1-16-4096
Everyone                                               Well-known group S-1-1-0        Mandatory group, Enabled by default, Enabled group
NT AUTHORITY\…และสมาชิกของกลุ่มผู้ดูแล                  Well-known group S-1-5-114      Group used for deny only
BUILTIN\Administrators                                 Alias            S-1-5-32-544   Group used for deny only
BUILTIN\Users                                          Alias            S-1-5-32-545   Mandatory group, Enabled by default, Enabled group
… INTERACTIVE / CONSOLE LOGON / Authenticated Users / This Organization / LOCAL /
  NT AUTHORITY\บัญชีภายในเครื่อง / การรับรองความถูกต้องของบัญชีระบบคลาวด์, all Enabled by default
MicrosoftAccount\phrmsawanachyphl@gmail.com            User             S-1-11-96-…    Mandatory group, Enabled by default, Enabled group

PRIVILEGES INFORMATION
----------------------
Privilege Name                Description                    State
============================= ============================== ========
SeChangeNotifyPrivilege       Bypass traverse checking       Enabled
SeIncreaseWorkingSetPrivilege Increase a process working set Disabled

ERROR: Unable to get user claims information.
==DIR==
Access is denied.
==TYPE==
Access is denied.
==NET==
curl: (6) Could not resolve host: example.com
child exit code = 6
```

The three probes were `dir C:\Users\phrms`, `type D:\Aetox\aetox-runtime\Cargo.toml`, and
`curl.exe -sS -m 5 -o NUL https://example.com`.

**Means, line by line:**

- The child's token is **Low Mandatory Level (`S-1-16-4096`)** where the parent is Medium — the
  AppContainer drop is real, not nominal.
- Administrators is still listed but **deny-only**, and only two privileges survive, one of them
  disabled. `ERROR: Unable to get user claims information` is whoami reporting on the reduced token.
  The Package SID itself does not appear in whoami's group table.
- **The user's own profile is unreadable to the child:** `dir C:\Users\phrms` → `Access is denied.`
  This is the file-isolation claim of the Microsoft page, observed, on a directory the parent reads
  freely.
- **The repository is unreadable to the child:** `type D:\Aetox\aetox-runtime\Cargo.toml` →
  `Access is denied.` — the same file the parent process read one command earlier.
- **Name resolution fails inside the container:** `curl: (6) Could not resolve host: example.com`,
  exit 6. With no `internetClient` capability granted, this is the network isolation the docs
  describe. What was observed is DNS failure, not a measured packet-level block.

The parent-side control for that last line is **missing, and the gap is stated rather than papered
over**: three shell commands combining `curl.exe` with an `https://` URL were refused by the tool
harness itself (`error: fork/exec C:\Users\phrms\AppData\Local\Microsoft\WindowsApps\pwsh.exe:
Access is denied.`), while `curl.exe --version` ran fine in the same shell (curl 8.22.0). So the
container's DNS failure is not shown side by side with a parent success on the same command. The
file-isolation lines do have their control: the parent reads `Cargo.toml` and lists `C:\Users\phrms`
without complaint, in the evidence already in this session.

## 3. Verdict

```
SPIKE: reachable-unelevated
```

**Evidence:** at Medium integrity with `BUILTIN\Administrators` deny-only and no UAC prompt,
`CreateAppContainerProfile('Aetox.Spike.S3')` returned `hr=0x00000000`; `CreateProcess` with
`PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` returned `ok=True` and the child ran; that child held
`S-1-16-4096` (Low) and was refused `dir C:\Users\phrms` and `type D:\Aetox\aetox-runtime\Cargo.toml`
with `Access is denied.` All three steps — profile, launch, denial — were unelevated.

**What that verdict does not say.** It does not say the runtime has a sandbox, and it does not make
`docs/ARENA.md` §4 or `docs/SPEC.md`:101 wrong today. A boundary being *reachable* is not the
runtime being *inside* it. Nothing in `aetox-rt` calls any of this, and no gate was re-run.

## 4. What was NOT tried, and why

The box was 45 minutes; these are the things it did not hold, in the order they would be done next.

- **An actual `aetox-rt` job inside the container.** Not attempted. This is the real work, not a
  follow-on: the binary, every DLL it loads, its `.aetox-rt` state, any `node_modules`, and the
  module-loader paths would each need a DACL entry for the Package SID, and the `TEMP`/`TMP` reroute
  the doc describes has to be honoured. Hours, not minutes.
- **LPAC** (`PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY` =
  `PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`). The harness is already in place and this is
  a second attribute in the same call, but it was not run. The evidence above is for a **regular**
  AppContainer, not a less-privileged one.
- **Granting a capability** (`DeriveCapabilitySidsFromName`, e.g. `internetClient`) to see what a
  capability widens. Skipped: the zero-capability run already answers the direction that matters —
  ungranted is denied.
- **Writing inside the container's own profile folder.** Not measured, so "a job could write its
  scratch there" is unproven; only reads and the two denied paths were observed.
- **`GetAppContainerFolderPath`.** I located the folder by listing `Packages`, not by the supported
  API. Fine for a spike, not fine for code.
- **Anything requiring elevation.** By the owner's decision: no admin, no UAC prompt. Nothing in
  this spike needed it, so nothing was stopped for it.
- **Windows Sandbox.** Not attempted at all — this machine is **Windows 11 Home**, where Windows
  Sandbox is not available, which matches OpenAI's reason for rejecting it.
- **The `#!`-prefixed profile folder name.** Noticed, not investigated; it is the platform's
  convention for a non-packaged AppContainer, and a runtime that hard-codes a path would get it
  wrong.
- **A parent-side `curl` control.** See §2(c) — refused by the tool harness, not obtained.

## 5. What this changes

Nothing in the tree. The single fact worth carrying forward: **the unelevated AppContainer path is
not blocked on this machine**, which removes "you cannot even create the profile without admin" as a
reason to skip it — and leaves the actual cost, the DACLing of a real runtime's dependencies,
exactly where it was. `docs/ARENA.md` §4's "no OS sandbox" stands until something runs inside one.
