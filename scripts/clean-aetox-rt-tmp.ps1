#requires -Version 7
<#
  Deletes the scratch `aetox-rt test` leaves under <root>\.aetox-rt\tmp:
    tests-batch  per-chunk bundles of one run (the big one: GBs per run)
    tests        per-run wrapper entries and run_file_dom bundles
    browser      browser-run bundles and wrappers
    bundle-*, esbuild-*   temp dirs of killed transform runs
  Caches and dist snapshots (svelte-cache*, epoch, store, fe-dist-*) are kept.

  A finished `aetox-rt test` now removes its own tests-batch dir; this script
  clears what older binaries or killed runs left, and can be scheduled daily.

  pwsh -NoProfile -File scripts/clean-aetox-rt-tmp.ps1 -Root D:\Aetox\aetox-runtime,D:\Aetox\Aetox\desktop\frontend
  pwsh -NoProfile -File scripts/clean-aetox-rt-tmp.ps1 -Root D:\Aetox\aetox-runtime -DryRun
  pwsh -NoProfile -File scripts/clean-aetox-rt-tmp.ps1 -Root D:\Aetox\aetox-runtime,D:\Aetox\Aetox\desktop\frontend -InstallTask
#>
param(
    [string[]]$Root = @(),
    [double]$OlderThanHours = 0,
    [switch]$DryRun,
    [switch]$InstallTask
)

$Root = @($Root | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim().Trim('"') } | Where-Object { $_ })
if ($Root.Count -eq 0) {
    $Root = @((Split-Path -Parent $PSScriptRoot))
}

if ($InstallTask) {
    $pwsh = (Get-Process -Id $PID).Path
    $roots = ($Root -join ',')
    $action = New-ScheduledTaskAction -Execute $pwsh -Argument "-NoProfile -File `"$PSCommandPath`" -Root `"$roots`""
    $trigger = New-ScheduledTaskTrigger -Daily -At '04:30'
    $settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -Hidden
    Register-ScheduledTask -TaskName 'AetoxRtTmpCleanup' -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
    Write-Host "Installed scheduled task AetoxRtTmpCleanup (daily 04:30) for: $roots"
    return
}

$cutoff = if ($OlderThanHours -gt 0) { (Get-Date).AddHours(-$OlderThanHours) } else { $null }
$total = 0.0
foreach ($r in $Root) {
    $tmp = Join-Path $r '.aetox-rt\tmp'
    if (-not (Test-Path -LiteralPath $tmp)) {
        Write-Host "skip (no tmp): $tmp"
        continue
    }
    $targets = @()
    foreach ($n in 'tests-batch', 'tests', 'browser') {
        $p = Join-Path $tmp $n
        if (Test-Path -LiteralPath $p) { $targets += Get-Item -LiteralPath $p }
    }
    $targets += Get-ChildItem -LiteralPath $tmp -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.PSIsContainer -and $_.Name -match '^(bundle|esbuild)-\d+$' }
    $freed = 0.0
    foreach ($t in $targets) {
        if ($cutoff) {
            $newest = Get-ChildItem -LiteralPath $t.FullName -Recurse -File -Force -ErrorAction SilentlyContinue |
                Sort-Object LastWriteTime -Descending | Select-Object -First 1
            $lm = if ($t.PSIsContainer) { if ($newest) { $newest.LastWriteTime } else { $t.LastWriteTime } } else { $t.LastWriteTime }
            if ($lm -gt $cutoff) { continue }
        }
        $bytes = if ($t.PSIsContainer) {
            (Get-ChildItem -LiteralPath $t.FullName -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
        } else {
            $t.Length
        }
        if (-not $bytes) { $bytes = 0 }
        if ($DryRun) {
            Write-Host ("would remove {0} ({1:N1} MB)" -f $t.FullName, ($bytes / 1MB))
        } else {
            Remove-Item -LiteralPath $t.FullName -Recurse -Force -ErrorAction Continue
            Write-Host ("removed {0} ({1:N1} MB)" -f $t.FullName, ($bytes / 1MB))
        }
        $freed += $bytes
    }
    $total += $freed
    Write-Host ("{0}: {1:N1} MB" -f $r, ($freed / 1MB))
}
Write-Host ("total: {0:N2} GB{1}" -f ($total / 1GB), $(if ($DryRun) { ' (dry run)' } else { '' }))
