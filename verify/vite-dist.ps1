# Builds the app's `dist/` twice — once with node, once with aetox-rt from the
# same tree and the same empty output directory — and compares every file by
# sha256. Exit 0 only when the two directories hold the same files with the same
# bytes.
#
#   pwsh verify/vite-dist.ps1                 # the app in D:\Aetox\Aetox\desktop\frontend
#   pwsh verify/vite-dist.ps1 -SkipBuild      # compare -NodeDist/-RtdDist as they are
#
# The app is the subject of the measurement, not a workspace: this writes only
# `dist/` (what the app's own `npm run build` writes) and the two copies under
# `fixtures\vite\`.
param(
  [string]$Frontend = 'D:\Aetox\Aetox\desktop\frontend',
  [string]$Rtd = (Join-Path (Split-Path -Parent $PSScriptRoot) 'bin\aetox-rt.exe'),
  [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$fx = Join-Path $root 'fixtures\vite'
$nodeDist = Join-Path $fx 'dist-node'
$aetoxDist = Join-Path $fx 'dist-aetox'
$vite = Join-Path $Frontend 'node_modules\vite\bin\vite.js'
$dist = Join-Path $Frontend 'dist'

function Clear-Dist {
  if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
}
function Take-Dist([string]$to) {
  if (Test-Path $to) { Remove-Item -Recurse -Force $to }
  Copy-Item -Recurse $dist $to
}
# relative path -> sha256, for one directory tree
function Map-Hashes([string]$dir) {
  $base = (Resolve-Path $dir).Path
  $map = @{}
  Get-ChildItem -Recurse -File $dir | ForEach-Object {
    $rel = $_.FullName.Substring($base.Length + 1)
    $map[$rel] = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
  }
  $map
}

if (-not $SkipBuild) {
  Write-Host "== node build"
  Clear-Dist
  Push-Location $Frontend
  try { & node $vite build | Out-Null } finally { Pop-Location }
  if ($LASTEXITCODE -ne 0) { Write-Host "vite-dist: node build failed ($LASTEXITCODE)"; exit 1 }
  Take-Dist $nodeDist

  Write-Host "== aetox-rt build"
  Clear-Dist
  Push-Location $Frontend
  try {
    & $Rtd run --json --allow-fs=D:\Aetox --allow-env=* --allow-run=* `
      --allow-native="$Frontend\node_modules" --max-heap=4096 --timeout=900s $vite build |
      Out-Null
  } finally { Pop-Location }
  if ($LASTEXITCODE -ne 0) { Write-Host "vite-dist: aetox-rt build failed ($LASTEXITCODE)"; exit 1 }
  Take-Dist $aetoxDist
}

$node = Map-Hashes $nodeDist
$aetox = Map-Hashes $aetoxDist
$missing = @($node.Keys | Where-Object { -not $aetox.ContainsKey($_) })
$extra = @($aetox.Keys | Where-Object { -not $node.ContainsKey($_) })
$differ = @($node.Keys | Where-Object { $aetox.ContainsKey($_) -and $aetox[$_] -ne $node[$_] })

Write-Host ("vite-dist: node {0} files, aetox-rt {1} files" -f $node.Count, $aetox.Count)
foreach ($m in $missing) { Write-Host "   missing in aetox-rt: $m" }
foreach ($x in $extra) { Write-Host "   only in aetox-rt:   $x" }
foreach ($d in $differ) { Write-Host "   differs:            $d" }

if ($missing.Count -or $extra.Count -or $differ.Count) {
  Write-Host ("vite-dist: {0} FAILED: {1} missing, {2} extra, {3} differ" -f `
      $node.Count, $missing.Count, $extra.Count, $differ.Count)
  exit 1
}
Write-Host "vite-dist: all $($node.Count) files byte-identical to node's"
exit 0
