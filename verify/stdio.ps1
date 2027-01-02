# K3 — stdin, raw stdout, readline, exit statuses, `--json` byte-identity and
# a compiled program's output. Lane S's acceptance script (brief §5.1 S1–S8).
#
#   pwsh -File verify/stdio.ps1
#
# Prints PASS or FAIL per case with what it saw, and exits 1 if any case failed.
# Every case runs bin\aetox-rt.exe; the byte-identity case also runs
# .aetox-rt\overnight\S\aetox-rt-before.exe, the binary built before raw output
# landed, and fails with a message when that reference is absent.
param(
  [string]$Aetox = '',
  [int]$BigIterations = 5
)
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
if (-not $Aetox) { $Aetox = Join-Path $PWD 'bin\aetox-rt.exe' }
$Aetox = (Resolve-Path $Aetox).Path
$node = (Get-Command node -ErrorAction SilentlyContinue)
$work = Join-Path $PWD '.aetox-rt\overnight\S\stdio'
New-Item -ItemType Directory -Force $work | Out-Null
$fail = 0
$skip = 0

function Case($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}
function Skipped($n, $why) { $script:skip++; "SKIP $n $why" }

# The program's stdout goes to a file, in bytes: PowerShell's `>` would re-encode
# text, so the redirection is done by cmd, which hands the fd over untouched.
function RunToFile($exe, $arguments, $outFile) {
  $line = '"' + $exe + '" ' + $arguments + ' > "' + $outFile + '" 2> "' + $outFile + '.err"'
  & cmd.exe /c $line
  return $LASTEXITCODE
}
function FeedFile($exe, $arguments, $inFile, $outFile) {
  $line = '"' + $exe + '" ' + $arguments + ' < "' + $inFile + '" > "' + $outFile + '" 2>&1'
  & cmd.exe /c $line
  return $LASTEXITCODE
}

# ---------------------------------------------------------------- S1 raw text
$hello = (& $Aetox run fixtures\ts\hello.ts 2>&1 | Out-String)
Case 'S1.raw-text' ($hello.Trim() -eq 'hello from aetox-runtime' -and $hello -notmatch '\{"v":0') `
  ("run hello.ts -> " + ($hello.Trim() -replace "`r?`n", ' / '))

# ------------------------------------------------------- S1 binary stdout
$binAetox = Join-Path $work 'binary-aetox.bin'
$binNode = Join-Path $work 'binary-node.bin'
$null = RunToFile $Aetox 'run verify\fixtures\stdio\binary-out.mjs' $binAetox
$codeAetox = $LASTEXITCODE
if ($node) {
  $null = RunToFile 'node' 'verify\fixtures\stdio\binary-out.mjs' $binNode
  $nodeCode = $LASTEXITCODE
  $hA = (Get-FileHash $binAetox -Algorithm SHA256).Hash
  $hN = (Get-FileHash $binNode -Algorithm SHA256).Hash
  $lenA = (Get-Item $binAetox).Length
  $lenN = (Get-Item $binNode).Length
  Case 'S1.binary' ($codeAetox -eq 0 -and $nodeCode -eq 0 -and $hA -eq $hN -and $lenA -eq $lenN) `
    "bytes $lenA vs node $lenN, sha256 $($hA.Substring(0, 12))… vs $($hN.Substring(0, 12))…"
} else {
  Skipped 'S1.binary' 'node is not on PATH'
}

# ------------------------------------------------------ S1 50 MB pipe wall
$big = Join-Path $work 'big.out'
$measure = {
  param($exe, $args_, $out)
  $line = '"' + $exe + '" ' + $args_ + ' > "' + $out + '"'
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  & cmd.exe /c $line
  $sw.Stop()
  return @($sw.Elapsed.TotalMilliseconds, $LASTEXITCODE)
}
if ($node) {
  $aetoxTimes = @()
  $nodeTimes = @()
  for ($i = 0; $i -lt $BigIterations; $i++) {
    $a = & $measure $Aetox 'run verify\fixtures\stdio\big-out.mjs' $big
    $aetoxTimes += [double]$a[0]
    $n = & $measure 'node' 'verify\fixtures\stdio\big-out.mjs' $big
    $nodeTimes += [double]$n[0]
  }
  $medA = ($aetoxTimes | Sort-Object)[[int]([math]::Floor($aetoxTimes.Count / 2))]
  $medN = ($nodeTimes | Sort-Object)[[int]([math]::Floor($nodeTimes.Count / 2))]
  $ratio = if ($medN -gt 0) { $medA / $medN } else { 99 }
  $size = (Get-Item $big).Length
  Case 'S1.50mb' ($ratio -le 1.5 -and $size -eq 52428800 -and $a[1] -eq 0) `
    ("50 MB median aetox {0:N0} ms, node {1:N0} ms, ratio {2:N2} (N={3}), bytes {4}" -f $medA, $medN, $ratio, $BigIterations, $size)
} else {
  Skipped 'S1.50mb' 'node is not on PATH'
}

# ------------------------------------------------------------ S1 exit status
& $Aetox run verify\fixtures\stdio\exit7.mjs > $null 2>&1
$e7 = $LASTEXITCODE
& $Aetox run verify\fixtures\stdio\exitcode.mjs > $null 2>&1
$ec = $LASTEXITCODE
Case 'S1.exit' ($e7 -eq 7 -and $ec -eq 3) "process.exit(7) -> $e7, process.exitCode=3 -> $ec"

# -------------------------------------------------- S1 uncaught error on stderr
$errFile = Join-Path $work 'throws.err'
& cmd.exe /c ('"' + $Aetox + '" run fixtures\ts\throws.ts 2> "' + $errFile + '"') | Out-Null
$errCode = $LASTEXITCODE
$errText = Get-Content $errFile -Raw
Case 'S1.error' ($errCode -eq 1 -and $errText -match 'throws\.ts:3' -and $errText -match 'TypeError: boom on line 3') `
  ("exit $errCode, stderr: " + (($errText -split "`r?`n" | Where-Object { $_.Trim() }) -join ' / '))

# ------------------------------------------------------------------- S2 stdin
$in = Join-Path $work 'in.txt'
Set-Content -Path $in -Value "alpha`nbeta`ngamma" -NoNewline -Encoding ascii
$upOut = Join-Path $work 'upper.out'
$null = FeedFile $Aetox 'run verify\fixtures\stdio\stdin-upper.mjs' $in $upOut
$upCode = $LASTEXITCODE
$up = (Get-Content $upOut -Raw) -replace "`r`n", "`n"
Case 'S2.upper' ($upCode -eq 0 -and $up.Trim() -eq "ALPHA`nBETA`nGAMMA") "stdin -> $($up.Trim() -replace "`r?`n", ' / ')"

$rlOut = Join-Path $work 'readline.out'
$null = FeedFile $Aetox 'run verify\fixtures\stdio\readline-lines.mjs' $in $rlOut
$rlCode = $LASTEXITCODE
$rl = (Get-Content $rlOut -Raw).Trim()
Case 'S2.readline' ($rlCode -eq 0 -and $rl -eq 'callback 3: alpha|beta|gamma') "readline -> $rl"

$rpOut = Join-Path $work 'readline-promises.out'
$null = FeedFile $Aetox 'run verify\fixtures\stdio\readline-promises.mjs' $in $rpOut
$rpCode = $LASTEXITCODE
$rp = (Get-Content $rpOut -Raw).Trim()
Case 'S2.readline-promises' ($rpCode -eq 0 -and $rp -eq 'promises 3: alpha|beta|gamma') "readline/promises -> $rp"

$faOut = Join-Path $work 'forawait.out'
$null = FeedFile $Aetox 'run verify\fixtures\stdio\for-await.mjs' $in $faOut
$faCode = $LASTEXITCODE
$fa = (Get-Content $faOut -Raw).Trim()
Case 'S2.for-await' ($faCode -eq 0 -and $fa -match '^for-await \d+: alpha') "for await -> $fa"

$pipeOut = Join-Path $work 'pipe.out'
$null = FeedFile $Aetox 'run verify\fixtures\stdio\pipe-echo.mjs' $in $pipeOut
$pipeCode = $LASTEXITCODE
$piped = (Get-Content $pipeOut -Raw).Trim()
Case 'S2.pipe' ($pipeCode -eq 0 -and $piped -eq 'alpha' + "`n" + 'beta' + "`n" + 'gamma') `
  "stdin.pipe(stdout) round-trips $((Get-Item $pipeOut).Length) bytes"

# isTTY is a property of the descriptor: a pipe is not a terminal.
$ttyOut = (& cmd.exe /c ('"' + $Aetox + '" -p "Boolean(process.stdin.isTTY)" < NUL') 2>&1 | Out-String).Trim()
Case 'S2.isTTY' ($ttyOut -eq 'false') "-p Boolean(process.stdin.isTTY) under a pipe -> $ttyOut"

# A paused stdin is not a reason to keep the loop turning: the program ends
# with the pipe still open.
$puOut = Join-Path $work 'pause.out'
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$null = FeedFile $Aetox 'run verify\fixtures\stdio\pause-unread.mjs' $in $puOut
$puCode = $LASTEXITCODE
$sw.Stop()
$pu = (Get-Content $puOut -Raw).Trim()
Case 'S2.paused' ($puCode -eq 0 -and $pu -match 'done' -and $sw.Elapsed.TotalSeconds -lt 10) `
  ("paused stdin: exit $puCode in {0:N1} s, output $($pu -replace "`r?`n", ' / ')" -f $sw.Elapsed.TotalSeconds)

# ... and an unref'd one is not either.
$urOut = Join-Path $work 'unref.out'
$null = FeedFile $Aetox 'run verify\fixtures\stdio\unref-stdin.mjs' $in $urOut
$urCode = $LASTEXITCODE
$ur = (Get-Content $urOut -Raw).Trim()
Case 'S2.unref' ($urCode -eq 0 -and $ur -match 'unref') "resume+unref: exit $urCode"

# ------------------------------------------------------------ S1 `-p` / `-e`
$pOut = ((& $Aetox -p '1+1' 2>&1 | Out-String).Trim() -replace "`r`n", "`n")
$eOut = ((& $Aetox -e 'console.log("e-lines");console.log("two")' 2>&1 | Out-String).Trim() -replace "`r`n", "`n")
Case 'S1.eval' ($pOut -eq '2' -and $eOut -eq "e-lines`ntwo") "-p 1+1 -> $pOut; -e two lines -> $($eOut -replace "`n", ' | ')"

# -------------------------------------------------------------------- S6 compile
$exe = Join-Path $work 'hi.exe'
$src = Join-Path $work 'hi.mjs'
Set-Content -Path $src -Value 'console.log("hi 1");' -Encoding ascii
& $Aetox compile -o $exe $src > $null 2>&1
$compileCode = $LASTEXITCODE
$exeOut = if (Test-Path $exe) { (& $exe 2>&1 | Out-String) } else { '' }
Case 'S6.compile' ($compileCode -eq 0 -and $exeOut.Trim() -eq 'hi 1') `
  ("compile exit $compileCode, program printed " + ($exeOut.Trim() -replace "`r?`n", ' / '))

# --------------------------------------------------- S1 `--json` byte identity
# The pre-change binary is the reference for D1: `run --json` must still print
# what it printed. The two fields that are a measurement rather than a value —
# the job's own duration and its peak heap — are normalised before the
# comparison, because two runs of the SAME binary differ in them; everything
# else is compared byte for byte.
$before = Join-Path $PWD '.aetox-rt\overnight\S\aetox-rt-before.exe'
$cases = @('fixtures\ts\hello.ts', 'fixtures\ts\throws.ts')
$cases += (Get-ChildItem fixtures\cli\*.mjs | ForEach-Object { 'fixtures\cli\' + $_.Name })
if (-not (Test-Path $before)) {
  Case 'S1.json-identity' $false "the pre-change binary $before is missing: it is the reference for D1"
} else {
  $diffCases = @()
  $brokenRef = $null
  $identical = 0
  foreach ($c in $cases) {
    $newOut = Join-Path $work 'new.json'
    $oldOut = Join-Path $work 'old.json'
    # The reference binary predates `--json`: back then the event stream *was*
    # `run`'s output, so `run <file>` on it is the byte source this compares to
    # `run --json <file>` on today's binary.
    & cmd.exe /c ('"' + $Aetox + '" run --json ' + $c + ' > "' + $newOut + '" 2>&1') | Out-Null
    $newCode = $LASTEXITCODE
    & cmd.exe /c ('"' + $before + '" run ' + $c + ' > "' + $oldOut + '" 2>&1') | Out-Null
    $oldCode = $LASTEXITCODE
    $norm = {
      param($p)
      $t = Get-Content $p -Raw
      if ($null -eq $t) { return '' }
      # The version string is a value of the build, not of the event shape: the
      # reference is 0.1.0 and today's binary carries whatever Cargo.toml says,
      # so comparing it would make this case fail on every release.
      $t = $t -replace '"ms":\d+', '"ms":N' -replace '"peak_heap_mb":\d+', '"peak_heap_mb":N' `
        -replace '"runtime":"aetox-rt [^"]*"', '"runtime":"aetox-rt V"'
      return ($t -replace "`r`n", "`n")
    }
    $a = & $norm $newOut
    $b = & $norm $oldOut
    # What `job.error` has gained since: whose failure it is, which has to be there
    # (docs/A1-TOOL-CONTRACT.md §3), and two fields beside it that say more.
    $errors = ([regex]'"ev":"job\.error"').Matches($a).Count
    $kinds = ([regex]'"ev":"job\.error"[^\n]*"kind":"(code|runtime|unsure|grant|package|limit)"').Matches($a).Count
    $a = $a -replace ',"kind":"\w+"', '' -replace ',"runtime_limits":\[[^\]]*\]', '' -replace ',"effects":true', ''
    # A reference that cannot run prints an error, not events. Say so, instead
    # of counting it as a case where today's runtime differs.
    if ($b -notmatch '^\{"v":') {
      $brokenRef = (($b -split "`n") | Where-Object { $_.Trim() } | Select-Object -First 1)
      break
    }
    if ($a -ceq $b -and $newCode -eq $oldCode -and $kinds -eq $errors) { $identical++ } else { $diffCases += $c }
  }
  if ($brokenRef) {
    Case 'S1.json-identity' $false "the reference aetox-rt-before.exe cannot run (exit $oldCode): $brokenRef"
  } else {
    Case 'S1.json-identity' ($diffCases.Count -eq 0) `
      "$identical/$($cases.Count) cases byte-identical to aetox-rt-before.exe (ms, peak_heap_mb and runtime version normalised, job.error's kind asserted)$(if ($diffCases.Count) { '; differ: ' + ($diffCases -join ', ') })"
  }
}

# ----------------------------------------------- `run --audit`, then `replay`
# The plain command, with no --json: the record it leaves must be enough for
# `replay` to print the same lines and end the same way, pass and fail alike.
foreach ($r in @(
    @{ name = 'pass'; entry = 'verify/fixtures/replay/det.mjs'; want = 0; lines = 6 },
    @{ name = 'fail'; entry = 'verify/fixtures/replay/throws.mjs'; want = 1; lines = 1 })) {
  $log = Join-Path $work "replay-$($r.name).jsonl"
  Remove-Item $log -ErrorAction SilentlyContinue
  $ran = @(& $Aetox run --deterministic "--audit=$log" $r.entry x 'y z' 2>$null)
  $ranCode = $LASTEXITCODE
  $events = @(& $Aetox replay "${log}:1" 2>$null | ForEach-Object { $_ | ConvertFrom-Json })
  $repCode = $LASTEXITCODE
  $again = @($events | Where-Object { $_.ev -eq 'out' } | ForEach-Object { $_.text })
  $records = @(Get-Content $log | Where-Object { $_ -match '"kind":"job"' }).Count
  Case "replay.$($r.name)" ($records -eq 1 -and $ran.Count -eq $r.lines -and ($ran -join "`n") -ceq ($again -join "`n") -and
    $ranCode -eq $r.want -and $repCode -eq $r.want) `
    "records $records, exit run=$ranCode replay=$repCode, lines run=$($ran.Count) replay=$($again.Count)"
}

# -------------------------------------------------------------------- summary
'---'
if ($skip -gt 0) { "skipped $skip case(s)" }
if ($fail -eq 0) { 'STDIO GREEN' } else { "STDIO RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
