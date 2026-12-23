# The Windows gate: the same finish lines verify/check.sh decides, run on native
# Windows against bin\aetox-rt.exe. F10 (numbers against Node) and F12 (byte
# parity against Node) stay in check.sh, where both runtimes run on one side.
#
#   pwsh -File verify/windows.ps1
#   pwsh -File verify/windows.ps1 -Only F26,F27     # re-run named lines only
#
# Each line prints PASS or FAIL with what the command showed; exit 1 if any FAIL.
param([string[]]$Only = @())
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$AETOX = Join-Path $PWD 'bin\aetox-rt.exe'
if (-not (Test-Path $AETOX)) { throw 'bin\aetox-rt.exe is missing: run verify/build-windows.ps1 first' }
$fail = 0

# `-Only` closes a skipped or red line without paying for the whole gate again.
# A partial run says so in its summary, so it is never read as the full gate.
$Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim().ToUpper() } | Where-Object { $_ })
$known = 'F2','F3','F4','F5','F6','F7','F8','F9','F11','F13','F23','F24','F25','F26','F27','F28','F29','F30','F32'
$unknown = @($Only | Where-Object { $known -notcontains $_ })
if ($unknown.Count) { throw "-Only names no such line: $($unknown -join ', ') (lines: $($known -join ', '))" }
function Want($n) { $Only.Count -eq 0 -or $Only -contains $n }

function Record($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}

function JsonLines($text) {
  $text -split "`r?`n" | Where-Object { $_.Trim() } | ForEach-Object {
    try { $_ | ConvertFrom-Json } catch { }
  }
}

function Report($events) { $events | Where-Object { $_.ev -eq 'report' } | Select-Object -Last 1 }

# Compilers, not programs written in Go: `go run` is a server, and only a build
# verb on go.exe's own command line makes it a compiler. Copied from
# verify/ai-smoke.ps1 so this gate reads the same rule as the bench scripts
# (bench/startup.py, bench/install.ps1, bench/http.ps1, ai-smoke.ps1).
function BuilderProcesses {
  @(
    Get-Process cargo, rustc, link -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process -Filter "Name='go.exe'" -ErrorAction SilentlyContinue |
      Where-Object { $_.CommandLine -and $_.CommandLine -match '(?i)\bgo(\.exe)?"?\s+(build|test|vet|install|generate)(\s|$)' } |
      ForEach-Object { [pscustomobject]@{ Name = 'go'; Id = $_.ProcessId } }
  )
}

# ------------------------------------------------------------------ F2
if (Want 'F2') {
  $hello = & $AETOX run --json fixtures\ts\hello.ts 2>&1 | Out-String
  $throws = & $AETOX run --json fixtures\ts\throws.ts 2>&1 | Out-String
  $h = JsonLines $hello | Where-Object { $_.ev -eq 'job.result' }
  $t = JsonLines $throws | Where-Object { $_.ev -eq 'job.error' }
  Record 'F2' ($h.ok -and $t.loc.file -like '*throws.ts' -and $t.loc.line -eq 3) `
    "hello ok=$($h.ok) ms=$($h.ms) | throws loc=$($t.loc.file):$($t.loc.line) exit=$LASTEXITCODE"
}

# ------------------------------------------------------------------ F3
if (Want 'F3') {
  $e3 = JsonLines (& $AETOX test fixtures\esm\ 2>&1 | Out-String)
  $r3 = Report $e3
  Record 'F3' ($r3.passed -eq 10 -and $r3.failed -eq 0) "passed=$($r3.passed)/$($r3.total) failed=$($r3.failed)"
}

# ------------------------------------------------------------------ F4
if (Want 'F4') {
  $e4 = JsonLines (& $AETOX test fixtures\strip\ 2>&1 | Out-String)
  $r4 = Report $e4
  # Nothing in this corpus is refused any more: the transform lowers enums,
  # namespaces, constructor parameter properties and decorators, so all 16 files
  # run. A refusal here means the lowering regressed to a "we cannot".
  $refused = @($e4 | Where-Object { $_.code -like 'unsupported-syntax:*' })
  Record 'F4' ($r4.passed -eq 16 -and $r4.total -eq 16 -and $refused.Count -eq 0) `
    "accepted $($r4.passed)/$($r4.total), refused $($refused.Count)"
}

# ------------------------------------------------------------------ F5
if (Want 'F5') {
  $srv = Start-Process python -ArgumentList '-m','http.server','8787','--bind','127.0.0.1','--directory','fixtures/api/httproot' -WindowStyle Hidden -PassThru
  Start-Sleep -Seconds 2
  try {
    $e5 = JsonLines (& $AETOX test --allow-fs=$PWD\.aetox-rt\tmp --allow-net=127.0.0.1:8787 --allow-env=PATH fixtures\api\ 2>&1 | Out-String)
    $r5 = Report $e5
  } finally {
    Stop-Process -Id $srv.Id -ErrorAction SilentlyContinue
  }
  Record 'F5' ($r5.passed -eq 12 -and $r5.failed -eq 0) "passed=$($r5.passed)/$($r5.total) with fs+net+env grants"
}

# ------------------------------------------------------------------ F6
if (Want 'F6') {
  $e6 = JsonLines (& $AETOX test fixtures\perm\ 2>&1 | Out-String)
  $denied = @($e6 | Where-Object { $_.code -like 'denied: *' })
  Record 'F6' ($denied.Count -eq 3) "denials=$($denied.Count): $($denied.code -join ' | ')"
}

# ------------------------------------------------------------------ F7
if (Want 'F7') {
  $e7 = JsonLines (& $AETOX test --max-rss=256MB fixtures\budget\ 2>&1 | Out-String)
  $r7 = Report $e7
  $killed = $e7 | Where-Object { $_.ev -eq 'test' -and $_.reason }
  Record 'F7' ($r7.passed -eq 9 -and $r7.killed -eq 1 -and $killed.reason -eq 'rss') `
    "9 pass, 1 killed reason=$($killed.reason), mechanism=$($r7.mechanism), peak=$($r7.peak_rss_mb) MB"
}

# ------------------------------------------------------------------ F8
if (Want 'F8') {
  $det = @()
  for ($i = 0; $i -lt 3; $i++) {
    $t8 = & $AETOX test --deterministic fixtures\det\ 2>&1 | Out-String
    # Every measurement field, not a list of three: runner_peak_rss_mb used to
    # be a constant 0 on Windows and is now the kernel's own high-water mark, so
    # it varies run to run the way wall_ms does — and this line compares bytes.
    $det += ($t8 -replace '"(ms|wall_ms|peak_rss_mb|runner_peak_rss_mb)":\d+', '"$1":N')
  }
  $same = ($det[0] -eq $det[1]) -and ($det[1] -eq $det[2])
  Record 'F8' $same "test --deterministic x3 identical=$same"
}

# ------------------------------------------------------------------ F9
if (Want 'F9') {
  # --workers=1 on purpose: this line measures isolation *inside one host* — a
  # timeout must not take its neighbours with it. It is not a reading of the CLI's
  # default --workers (4), which is measured elsewhere; pinning it here keeps the
  # line testing what its assertion (hosts -eq 1) is about.
  $e9 = JsonLines (& $AETOX test --workers=1 --timeout=1s fixtures\isolation\ 2>&1 | Out-String)
  $r9 = Report $e9
  Record 'F9' ($r9.passed -eq 19 -and $r9.timeouts -eq 1 -and $r9.hosts -eq 1) `
    "passed=$($r9.passed)/$($r9.total), timeouts=$($r9.timeouts), hosts=$($r9.hosts)"
}

# ------------------------------------------------------------------ F11
if (Want 'F11') {
  & $AETOX fetch 2>&1 | Out-Null
  $e11 = JsonLines (& $AETOX test fixtures\pkg\ 2>&1 | Out-String)
  $r11 = Report $e11
  Record 'F11' ($r11.passed -eq 1) "fetch exit=$LASTEXITCODE, pkg passed=$($r11.passed)/$($r11.total)"
}

# ------------------------------------------------------------------ F13
if (Want 'F13') {
  $golden = Get-Content fixtures\golden\svelte.txt -Raw
  if (-not (Test-Path .aetox-rt\node-svelte)) {
    Record 'F13' $false 'fixtures/golden/svelte.txt exists but .aetox-rt/node-svelte does not'
  } else {
    $root = $PWD
    Push-Location .aetox-rt\node-svelte
    try {
      $raw = & $AETOX run --json --allow-fs=$root --timeout=180s $root\fixtures\svelte\compile.mjs 2>&1 | Out-String
    } finally {
      Pop-Location
    }
    $text = (JsonLines $raw | Where-Object { $_.ev -eq 'out' } | ForEach-Object { $_.text }) -join "`n"
    $want = ($golden -split "`r?`n" | Where-Object { $_ } ) -join "`n"
    $digest = if ($text -match 'digest (\d+)') { $Matches[1] } else { '?' }
    Record 'F13' ($text -eq $want) "digest=$digest, byte-identical to the golden=$($text -eq $want)"
  }
}

# ------------------------------------------------------------------ F23
if (Want 'F23') {
  # TLS both ways against a real node, and refusing a chain nobody trusts.
  $tlsOut = & pwsh -NoProfile -File verify\tls-wire.ps1 2>&1 | Out-String
  $tlsLast = ($tlsOut -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
  Record 'F23' ($LASTEXITCODE -eq 0) "tls-wire: $tlsLast"
  if ($LASTEXITCODE -ne 0) { Write-Output $tlsOut }
}

# ------------------------------------------------------------------ F24
if (Want 'F24') {
  # child_process: stdio, exit codes, and the run grant refusing what it did not
  # name. The grant list is the one the fixture documents.
  $childOut = & $AETOX run --json --allow-run=node --allow-run=cmd --allow-run=aetox-no-such-program `
    --allow-fs=. --timeout=60s fixtures\child\spawn.mjs 2>&1 | Out-String
  $childText = (JsonLines $childOut | Where-Object { $_.ev -eq 'out' } | ForEach-Object { $_.text }) -join "`n"
  $childSummary = ($childText -split "`r?`n" | Where-Object { $_ -match '^child-spawn ' })
  Record 'F24' ($LASTEXITCODE -eq 0 -and $childSummary -match ' ok ') $childSummary
  if ($LASTEXITCODE -ne 0) { Write-Output $childText }
}

# ------------------------------------------------------------------ F25
if (Want 'F25') {
  # K3: stdin, raw stdout, readline, exit statuses, `--json` byte-identity and a
  # compiled program's output (lane S's acceptance script).
  $stdioOut = & pwsh -NoProfile -File verify\stdio.ps1 2>&1 | Out-String
  $stdioLast = ($stdioOut -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
  Record 'F25' ($LASTEXITCODE -eq 0) "stdio: $stdioLast"
  if ($LASTEXITCODE -ne 0) { Write-Output $stdioOut }
}

# ------------------------------------------------------------------ F26
if (Want 'F26') {
  # K5: startup, one line per runtime plus the two ratios. A measurement line: it
  # goes red when the bench did not produce its table, not when the ratio misses
  # the target (that is the scoreboard's judgement, and a number in a gate is how
  # a threshold gets quietly changed).
  $startupOut = & python -I verify\bench\startup.py 30 2>&1 | Out-String
  $startupCode = $LASTEXITCODE
  $startupRatios = (($startupOut -split "`r?`n") | Where-Object { $_ -match '^RATIO ' }) -join '; '
  if ($startupCode -eq 0 -and $startupRatios -ne '') {
    Record 'F26' $true "startup: $startupRatios"
  } elseif ($startupOut -match 'cargo/rustc/go/link is running') {
    # The bench refuses to produce a number while a build is running (brief §3).
    # That is the measurement declining, not this line failing: the row is green
    # in a quiet window, and the refusal is printed rather than hidden. Whether a
    # build really is running is decided by the bench's own rule, not by the
    # message: a long-lived `go run ./cmd/modelmux` is a server and used to turn
    # this row into a SKIP it had no reason to be.
    if (BuilderProcesses) {
      'SKIP F26 startup: refused to measure — a cargo/rustc/go/link process is alive (re-run in a quiet window)'
    } else {
      Record 'F26' $false "startup: refused to measure but no cargo/rustc/link or go build is alive (exit $startupCode)"
      Write-Output ($startupOut -split "`r?`n" | Select-Object -Last 25)
    }
  } else {
    Record 'F26' $false "startup: no numbers (exit $startupCode)"
    Write-Output ($startupOut -split "`r?`n" | Select-Object -Last 25)
  }
}

# ------------------------------------------------------------------ F27
if (Want 'F27') {
  # K8: the seven-dependency AI project, run on node, aetox-rt and bun with the
  # output blocks compared line for line.
  $smokeOut = & pwsh -NoProfile -File verify\ai-smoke.ps1 2>&1 | Out-String
  $smokeCode = $LASTEXITCODE
  $smokeLast = ($smokeOut -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
  if ($smokeCode -eq 0) {
    Record 'F27' $true "ai-smoke: $smokeLast"
  } elseif ($smokeOut -match 'cargo/rustc/go/link is running') {
    # Same rule as F26: the skip belongs to a real compiler, and a `go run`
    # server is not one.
    if (BuilderProcesses) {
      'SKIP F27 ai-smoke: refused to measure — a cargo/rustc/go/link process is alive (re-run in a quiet window)'
    } else {
      Record 'F27' $false "ai-smoke: refused to measure but no cargo/rustc/link or go build is alive (exit $smokeCode)"
      Write-Output ($smokeOut -split "`r?`n" | Select-Object -Last 25)
    }
  } else {
    Record 'F27' $false "ai-smoke: $smokeLast"
    Write-Output ($smokeOut -split "`r?`n" | Select-Object -Last 25)
  }
}

# ------------------------------------------------------------------ F28
if (Want 'F28') {
  # N3: one behaviour file, one `check=` line per behaviour, run on node and on
  # aetox-rt and compared line for line. Node is the answer key; the detail
  # names the first line that differs, so a drift says which behaviour moved.
  $nodeExe = (Get-Command node -ErrorAction SilentlyContinue)
  if (-not $nodeExe) {
    'SKIP F28 n3-behaviour: node is not on PATH'
  } else {
    $n3Want = @(& $nodeExe.Source verify\fixtures\n3-behaviour.mjs 2>$null)
    $n3WantCode = $LASTEXITCODE
    $n3Got = @(& $AETOX run -A verify\fixtures\n3-behaviour.mjs 2>$null)
    $n3GotCode = $LASTEXITCODE
    $n3First = $null
    $n3Lines = [Math]::Max($n3Want.Count, $n3Got.Count)
    for ($i = 0; $i -lt $n3Lines; $i++) {
      $want = if ($i -lt $n3Want.Count) { $n3Want[$i] } else { '<missing>' }
      $got = if ($i -lt $n3Got.Count) { $n3Got[$i] } else { '<missing>' }
      if ($want -cne $got) {
        $n3First = "line $($i + 1): node=$want | aetox=$got"
        break
      }
    }
    if ($n3WantCode -eq 0 -and $n3GotCode -eq 0 -and $n3Want.Count -gt 0 -and $null -eq $n3First) {
      Record 'F28' $true "n3-behaviour: $($n3Want.Count) lines identical"
    } else {
      if ($n3First) { $n3Why = $n3First }
      elseif ($n3WantCode -ne 0) { $n3Why = "node exited $n3WantCode" }
      elseif ($n3GotCode -ne 0) { $n3Why = "aetox-rt exited $n3GotCode" }
      elseif ($n3Want.Count -eq 0) { $n3Why = 'node produced no lines' }
      else { $n3Why = "line counts differ: node=$($n3Want.Count) aetox=$($n3Got.Count)" }
      Record 'F28' $false "n3-behaviour: $n3Why"
      Write-Output ($n3Got | Select-Object -Last 25)
    }
  }
}

# ------------------------------------------------------------------ F29
if (Want 'F29') {
  # N4: the tool that decides parity decides, and it fails closed. The selftest
  # runs it against a fixture pair whose answer is known (one break each way, one
  # both-red, one same) and checks every row; then the same pair is fed to the
  # tool for real, and a corpus with breaks must exit 1 - a tool that exited 0
  # there would call a broken corpus green, which is the one failure this line
  # exists to catch. No vitest runs here: the gate stays fast.
  $nodeExe = (Get-Command node -ErrorAction SilentlyContinue)
  if (-not $nodeExe) {
    'SKIP F29 parity-tool: node is not on PATH'
  } else {
    $p29self = & $nodeExe.Source bench\parity.mjs --selftest 2>&1 | Out-String
    $p29selfCode = $LASTEXITCODE
    $p29selfLast = ($p29self -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
    $p29pair = & $nodeExe.Source bench\parity.mjs --ours=bench\fixtures\parity\ours.ndjson --vitest=bench\fixtures\parity\vitest.json 2>&1 | Out-String
    $p29pairCode = $LASTEXITCODE
    $p29pairLast = ($p29pair -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
    $p29ok = ($p29selfCode -eq 0) -and ($p29selfLast -like 'selftest: OK*') -and
             ($p29pairCode -eq 1) -and ($p29pairLast -eq 'differing=2')
    Record 'F29' $p29ok "parity-tool: $p29selfLast | fixture pair exit=$p29pairCode last=$p29pairLast"
    if (-not $p29ok) {
      Write-Output ($p29self -split "`r?`n" | Select-Object -Last 25)
      Write-Output ($p29pair -split "`r?`n" | Select-Object -Last 10)
    }
  }
}

# ------------------------------------------------------------------ F30
if (Want 'F30') {
  # A script a job starts is inside an AppContainer, and loses what it was not
  # granted — with the same script and boundary off printing the secret as the
  # control (docs/specs/2026-12-15-v0.3.2-boundary.md §2).
  $sbOut = & pwsh -NoProfile -File verify\sandbox.ps1 2>&1 | Out-String
  $sbCode = $LASTEXITCODE
  $sbLast = (($sbOut -split "`r?`n" | Where-Object { $_.Trim() }) | Select-Object -Last 1)
  if ($sbCode -eq 2) {
    "SKIP F30 sandbox-scripts: $sbLast"
  } else {
    Record 'F30' ($sbCode -eq 0) "sandbox-scripts: $sbLast"
    if ($sbCode -ne 0) { Write-Output $sbOut }
  }
}

# ------------------------------------------------------------------ F32
if (Want 'F32') {
  # What one MCP session promises an agent: every call runs the file on disk now,
  # no call raises the session's grants, and memory, output and cancellation are
  # bounded per call.
  $msOut = & node verify\mcp-session.mjs $AETOX 2>&1 | Out-String
  $msCode = $LASTEXITCODE
  $msLast = (($msOut -split "`r?`n" | Where-Object { $_.Trim() }) | Select-Object -Last 1)
  Record 'F32' ($msCode -eq 0) "mcp-session: $msLast"
  if ($msCode -ne 0) { ($msOut -split "`r?`n") -match '^FAIL' }
}

# ------------------------------------------------------------------ summary
'---'
$scope = if ($Only.Count) { " (partial: $($Only -join ', ') only)" } else { '' }
if ($fail -eq 0) { "WINDOWS GATE GREEN$scope" } else { "WINDOWS GATE RED: $fail line(s) failed$scope" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
