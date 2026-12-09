param(
    [Parameter(Mandatory = $true)][string]$OutDir,
    [Parameter(Mandatory = $true)][string]$BackendBinary,
    [Parameter(Mandatory = $true)][string]$DesktopBinary,
    [switch]$SkipDeployQt,
    [switch]$SkipInstaller
)
$ErrorActionPreference = "Stop"

$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$outAbs = [System.IO.Path]::GetFullPath($OutDir)
$stage = Join-Path $outAbs "stage"

if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage,
    (Join-Path $stage "browser-extension"),
    (Join-Path $stage "hooks"),
    (Join-Path $stage "doc") | Out-Null

Copy-Item -Force $BackendBinary (Join-Path $stage "cortexos.exe")
Copy-Item -Force (Join-Path (Split-Path -Parent $BackendBinary) "cortex-cli.exe") (Join-Path $stage "cortex-cli.exe")
Copy-Item -Force $DesktopBinary (Join-Path $stage "cortexos-desktop.exe")
Copy-Item -Force (Join-Path $repo "packaging\windows\cortexos-maintenance.ps1") (Join-Path $stage "cortexos-maintenance.ps1")
Copy-Item -Force (Join-Path $repo "packaging\windows\cortexos-maintenance-task.xml") (Join-Path $stage "cortexos-maintenance-task.xml")
Copy-Item -Force (Join-Path $repo "packaging\windows\cortexos-capture-task.xml") (Join-Path $stage "cortexos-capture-task.xml")
Copy-Item -Force (Join-Path $repo "browser-extension\*") (Join-Path $stage "browser-extension\")
Copy-Item -Force (Join-Path $repo "hooks\*") (Join-Path $stage "hooks\")
# Palettes ship beside the executable so they can be edited and hot-reloaded.
New-Item -ItemType Directory -Force -Path (Join-Path $stage "palettes") | Out-Null
Copy-Item -Force (Join-Path $repo "desktop\palettes\*.json") (Join-Path $stage "palettes\")
Copy-Item -Force (Join-Path $repo "desktop\atlas\Z-Anatomy-LICENSE.txt") (Join-Path $stage "doc\Z-Anatomy-LICENSE.txt")
Copy-Item -Force (Join-Path $repo "desktop\atlas\README.md") (Join-Path $stage "doc\atlas.md")
Copy-Item -Force (Join-Path $repo "desktop\editor\THIRD_PARTY_LICENSES.txt") (Join-Path $stage "doc\CodeMirror-LICENSES.txt")

if (-not $SkipDeployQt) {
    $windeployqt = Get-Command windeployqt6.exe -ErrorAction SilentlyContinue
    if (-not $windeployqt) { $windeployqt = Get-Command windeployqt.exe -ErrorAction SilentlyContinue }
    if (-not $windeployqt) {
        throw "windeployqt6.exe not found on PATH. Install Qt 6 (Quick + WebEngine) or pass -SkipDeployQt."
    }
    & $windeployqt.Source --release --qmldir (Join-Path $repo "desktop") (Join-Path $stage "cortexos-desktop.exe")
}

$versionLine = Select-String -Path (Join-Path $repo "Cargo.toml") -Pattern '^version = "([^"]+)"' | Select-Object -First 1
$version = $versionLine.Matches[0].Groups[1].Value
$zipPath = Join-Path $outAbs "cortexos-$version-windows-x64.zip"
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zipPath

if (-not $SkipInstaller) {
    $iscc = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($iscc) {
        & $iscc.Source "/DAppVersion=$version" "/DStageDir=$stage" "/DOutputDir=$outAbs" (Join-Path $repo "packaging\windows\cortexos.iss")
    } else {
        Write-Warning "ISCC.exe (Inno Setup) not found; created portable archive at $zipPath only."
    }
}
