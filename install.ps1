# Installs cortexos + cortex-cli to %LOCALAPPDATA%\cortexos\bin and adds it to your PATH.
#   irm https://raw.githubusercontent.com/shahaklt/cortexos/main/install.ps1 | iex
# Private repo: set $env:GH_TOKEN first. Updates later: cortex-cli update (also automatic daily).
$ErrorActionPreference = "Stop"
$repo = "shahaklt/cortexos"; $t = "x86_64-pc-windows-msvc"
$dest = Join-Path $env:LOCALAPPDATA "cortexos\bin"; New-Item -ItemType Directory -Force $dest | Out-Null
$h = @{ "User-Agent" = "cortex-install" }; if ($env:GH_TOKEN) { $h.Authorization = "Bearer $env:GH_TOKEN" }
$rel = Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -Headers $h
function Get-Asset($n) {
  $a = $rel.assets | Where-Object name -eq $n | Select-Object -First 1
  $tmp = New-TemporaryFile
  Invoke-WebRequest $a.url -Headers ($h + @{ Accept = "application/octet-stream" }) -OutFile $tmp
  $tmp
}
$sums = Get-Content (Get-Asset "SHA256SUMS")
foreach ($b in "cortexos", "cortex-cli") {
  $f = "$b-$t.exe"; $tmp = Get-Asset $f
  $want = ($sums | Where-Object { $_ -match [regex]::Escape($f) } | ForEach-Object { ($_ -split "\s+")[0] })
  if ((Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower() -ne $want.ToLower()) { throw "checksum mismatch for $f" }
  Move-Item $tmp (Join-Path $dest "$b.exe") -Force
}
Copy-Item (Join-Path $dest "cortex-cli.exe") (Join-Path $dest "cortex.exe") -Force
$p = [Environment]::GetEnvironmentVariable("Path", "User")
if ($p -notlike "*$dest*") { [Environment]::SetEnvironmentVariable("Path", "$p;$dest", "User") }
Write-Host "installed to $dest. Open a new terminal and run: cortex"
