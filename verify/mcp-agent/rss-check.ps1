# M4's cross-check: one warm session runs 200 calls, and the same live process
# is read by three independent tools — GetProcessMemoryInfo (the gate's path),
# System.Diagnostics.Process (.NET) and tasklist. A number this small is worth
# doubting, so the report quotes all three.
#
#   pwsh -File verify/mcp-agent/rss-check.ps1
#   pwsh -File verify/mcp-agent/rss-check.ps1 -Calls 50
#
# Prints the server's pid, the three readings, the driver's exit code and its
# result file. The session is held open (-HoldMs) so the readings land while the
# process is alive; PeakWorkingSetSize is monotonic, so the peak is exact even if
# the sample is late.
param([int]$Calls = 200, [int]$HoldMs = 6000)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
$bin = Join-Path $root 'bin\aetox-rt.exe'
$node = (Get-Command node -ErrorAction SilentlyContinue).Source
$driver = Join-Path $root '.aetox-rt\ai-proj\.mcp-agent-run\session.mjs'
$dir = Join-Path $root '.aetox-rt\tmp\mcp-agent\rss-check'
if (-not $node) { 'FAIL rss-check: node is not on PATH'; exit 1 }
if (-not (Test-Path -LiteralPath $bin)) { 'FAIL rss-check: bin\aetox-rt.exe is missing'; exit 1 }
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $driver) | Out-Null
Copy-Item -Path (Join-Path $PSScriptRoot 'session.mjs') -Destination $driver -Force
Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item -Path (Join-Path $PSScriptRoot 'jobs\hello.mjs') -Destination (Join-Path $dir 'hello.mjs') -Force
$cfgPath = Join-Path $dir 'cfg.json'
$pidPath = Join-Path $dir 'pid.txt'
$resPath = Join-Path $dir 'res.json'
$cfg = @{
  mode = 'session'; bin = $bin; serverCwd = $dir; serverArgs = @('mcp', '--cwd', $dir)
  entry = 'hello.mjs'; calls = $Calls; holdMs = $HoldMs; pidFile = $pidPath; resultFile = $resPath
}
($cfg | ConvertTo-Json -Depth 5) | Set-Content -LiteralPath $cfgPath -Encoding utf8
Remove-Item -LiteralPath $pidPath, $resPath -ErrorAction SilentlyContinue
# $driver, not $PSScriptRoot\session.mjs: the copy under ai-proj is what can
# resolve @modelcontextprotocol/sdk (@see README.md in this folder).
$proc = Start-Process -FilePath $node -ArgumentList @("`"$driver`"", "`"$cfgPath`"") `
  -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $dir 'out.txt') -RedirectStandardError (Join-Path $dir 'err.txt')
$serverPid = 0
for ($i = 0; $i -lt 300; $i++) {
  if (Test-Path -LiteralPath $pidPath) {
    try {
      $j = [System.IO.File]::ReadAllText($pidPath)
      if ($j) { $serverPid = [int](@($j | ConvertFrom-Json))[0] }
    } catch { }
  }
  if ($serverPid -gt 0) { break }
  Start-Sleep -Milliseconds 20
}
if ($serverPid -le 0) {
  'FAIL rss-check: the driver never reported a pid'
  Get-Content -LiteralPath (Join-Path $dir 'err.txt') -ErrorAction SilentlyContinue | Select-Object -Last 5
  try { $proc.Kill($true) } catch { }
  exit 1
}
$gp = Get-Process -Id $serverPid
"pid: $serverPid ($($gp.ProcessName))"
"dotnet: workingSet=$($gp.WorkingSet64) peak=$($gp.PeakWorkingSet64) private=$($gp.PrivateMemorySize64)"
# The gate's own reader, so this script checks the path the table's M4 came from.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class RssCheck {
  [StructLayout(LayoutKind.Sequential)]
  public struct PMC {
    public uint cb; public uint PageFaultCount;
    public UIntPtr PeakWorkingSetSize; public UIntPtr WorkingSetSize;
    public UIntPtr QuotaPeakPagedPoolUsage; public UIntPtr QuotaPagedPoolUsage;
    public UIntPtr QuotaPeakNonPagedPoolUsage; public UIntPtr QuotaNonPagedPoolUsage;
    public UIntPtr PagefileUsage; public UIntPtr PeakPagefileUsage;
  }
  [DllImport("psapi.dll", SetLastError = true)]
  static extern bool GetProcessMemoryInfo(IntPtr hProcess, ref PMC counters, uint cb);
  public static long[] Of(int pid) {
    using (var p = System.Diagnostics.Process.GetProcessById(pid)) {
      var c = new PMC(); c.cb = (uint)Marshal.SizeOf(typeof(PMC));
      if (!GetProcessMemoryInfo(p.Handle, ref c, c.cb)) return new long[] { -1, -1, -1 };
      return new long[] { (long)c.WorkingSetSize, (long)c.PeakWorkingSetSize, (long)c.PagefileUsage };
    }
  }
}
'@
$m = [RssCheck]::Of($serverPid)
"psapi: workingSet=$($m[0]) peak=$($m[1]) pagefile=$($m[2])"
try { tasklist /FI "PID eq $serverPid" /FO CSV | Select-Object -Last 1 } catch { }
$proc.WaitForExit()
"driver exit: $($proc.ExitCode)"
if (Test-Path -LiteralPath $resPath) {
  $events = @(Get-Content -LiteralPath $resPath -Raw | ConvertFrom-Json)
  # $ev, not $calls: PowerShell variable names are case-insensitive and $Calls is
  # this script's [int] parameter.
  $ev = $events | Where-Object { $_.ev -eq 'calls' } | Select-Object -First 1
  "calls: $($ev.okCount)/$Calls ok"
}
