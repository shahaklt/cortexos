# Build the desktop, open the viz gallery, and save a screenshot. Usage:
#   .\tools\run-gallery.ps1 -Shot $env:TEMP\gallery.png [-NoBuild] [-Keep]
param([string]$Shot = "$env:TEMP\cb-gallery.png", [string]$Page = "parts", [switch]$NoBuild, [switch]$Keep, [int]$Wait = 5)
$ErrorActionPreference = "Continue"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Get-Process corpusbrain-desktop -ErrorAction SilentlyContinue | Stop-Process -Force
if (-not $NoBuild) {
    & (Join-Path $PSScriptRoot "dev-windows.ps1") -Only desktop *>&1 | Out-File -Encoding utf8 "$env:TEMP\cb-desktop.log"
    $errors = Select-String -Path "$env:TEMP\cb-desktop.log" -Pattern ': error|fatal error C'
    if ($errors) { $errors | ForEach-Object { $_.Line }; exit 1 }
}
$env:PATH = "C:\Qt\6.8.1\msvc2022_64\bin;$env:PATH"
$env:CORPUSBRAIN_VIZ_GALLERY = "1"
# GUI-subsystem apps send Qt messages to the debugger stream unless told otherwise.
$env:QT_FORCE_STDERR_LOGGING = "1"
$env:CORPUSBRAIN_VIZ_PAGE = $Page
$env:CORPUSBRAIN_PALETTE_DIR = Join-Path $repo "desktop\palettes"
$process = Start-Process -FilePath (Join-Path $repo "desktop\build\release\corpusbrain-desktop.exe") `
    -ArgumentList (Join-Path $repo "target\debug\corpusbrain.exe"), "$env:TEMP\cb-gallery.db" `
    -PassThru -RedirectStandardError "$env:TEMP\cb-gallery.err"
Start-Sleep $Wait
if ($process.HasExited) { "exited $($process.ExitCode)"; Get-Content "$env:TEMP\cb-gallery.err"; exit 1 }
& (Join-Path $PSScriptRoot "shot-window.ps1") -ProcessId $process.Id -Out $Shot
Get-Content "$env:TEMP\cb-gallery.err" | Select-String -Pattern 'qml|QML|error|warning' | Select-Object -First 15 | ForEach-Object { $_.Line }
if (-not $Keep) { Stop-Process -Id $process.Id -Force }
