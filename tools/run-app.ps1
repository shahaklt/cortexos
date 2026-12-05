# Build the desktop and open the real app on a given record, then screenshot it. Usage:
#   .\tools\run-app.ps1 -Record $env:TEMP\cb-demo.db [-Shot path] [-NoBuild] [-Keep] [-Wait 8]
param([Parameter(Mandatory = $true)][string]$Record, [string]$Shot = "$env:TEMP\cb-app.png",
      [switch]$NoBuild, [switch]$Keep, [switch]$Demo, [int]$Wait = 8, [int]$Width = 0, [int]$Height = 0,
      [string]$Desktop = "", [string]$Backend = "")
$ErrorActionPreference = "Continue"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Get-Process corpusbrain-desktop -ErrorAction SilentlyContinue | Stop-Process -Force
if (-not $NoBuild) {
    & (Join-Path $PSScriptRoot "dev-windows.ps1") -Only desktop *>&1 | Out-File -Encoding utf8 "$env:TEMP\cb-desktop.log"
    $errors = Select-String -Path "$env:TEMP\cb-desktop.log" -Pattern ': error|fatal error C'
    if ($errors) { $errors | ForEach-Object { $_.Line }; exit 1 }
}
$env:PATH = "C:\Qt\6.8.1\msvc2022_64\bin;$env:PATH"
Remove-Item Env:CORPUSBRAIN_VIZ_GALLERY -ErrorAction SilentlyContinue
# GUI-subsystem apps send Qt messages to the debugger stream unless told otherwise.
$env:QT_FORCE_STDERR_LOGGING = "1"
# Demo-window mode skips the first-run trust prompt so screenshots show the canvas.
if ($Demo) { $env:CORPUSBRAIN_DEMO_WINDOW = "1" } else { Remove-Item Env:CORPUSBRAIN_DEMO_WINDOW -ErrorAction SilentlyContinue }
$env:CORPUSBRAIN_PALETTE_DIR = Join-Path $repo "desktop\palettes"
# -Desktop/-Backend run another build (for side-by-side comparisons).
if (-not $Desktop) { $Desktop = Join-Path $repo "desktop\build\release\corpusbrain-desktop.exe" }
if (-not $Backend) { $Backend = Join-Path $repo "target\debug\corpusbrain.exe" }
$process = Start-Process -FilePath $Desktop -ArgumentList $Backend, $Record `
    -PassThru -RedirectStandardError "$env:TEMP\cb-app.err"
Start-Sleep $Wait
if ($process.HasExited) { "exited $($process.ExitCode)"; Get-Content "$env:TEMP\cb-app.err"; exit 1 }
& (Join-Path $PSScriptRoot "shot-window.ps1") -ProcessId $process.Id -Out $Shot -Width $Width -Height $Height
Get-Content "$env:TEMP\cb-app.err" | Select-String -Pattern 'qml|QML|rror|arning' | Select-Object -First 15 | ForEach-Object { $_.Line }
if (-not $Keep) { Stop-Process -Id $process.Id -Force }
