# Developer build on Windows: loads the MSVC environment, then builds the Rust backend and/or
# the Qt desktop out of tree. Usage:
#   .\tools\dev-windows.ps1                 # backend (debug) + desktop (release)
#   .\tools\dev-windows.ps1 -Only backend   # or -Only desktop
#   .\tools\dev-windows.ps1 -Only tests     # build and run the QML tests offscreen
#   .\tools\dev-windows.ps1 -Test           # also run cargo test
param(
    [ValidateSet("all", "backend", "desktop", "tests")][string]$Only = "all",
    [string]$QtDir = $(if ($env:QTDIR) { $env:QTDIR } else { "C:\Qt\6.8.1\msvc2022_64" }),
    [switch]$Release,
    [switch]$Test
)
# Native tools write warnings to stderr; failures are caught through $LASTEXITCODE instead.
$ErrorActionPreference = "Continue"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

function Import-MsvcEnvironment {
    if (Get-Command cl.exe -ErrorAction SilentlyContinue) { return }
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $install = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $install) { throw "Visual Studio C++ build tools not found." }
    $vcvars = Join-Path $install "VC\Auxiliary\Build\vcvars64.bat"
    # vcvars prints a harmless vswhere warning on stderr; silence it so Stop mode does not trip.
    cmd /c "`"$vcvars`" >nul 2>&1 && set" | ForEach-Object {
        if ($_ -match "^([^=]+)=(.*)$") { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
    }
}

Import-MsvcEnvironment
$env:PATH = "$QtDir\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"

Push-Location $repo
try {
    if ($Only -eq "all" -or $Only -eq "backend") {
        $profileArgs = if ($Release) { @("--release") } else { @() }
        cargo build --locked @profileArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
        if ($Test) {
            cargo test --locked
            if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
        }
    }
    if ($Only -eq "tests") {
        New-Item -ItemType Directory -Force desktop\tests\build | Out-Null
        Push-Location desktop\tests\build
        try {
            qmake ..\tests.pro
            if ($LASTEXITCODE -ne 0) { throw "qmake failed" }
            nmake /nologo release
            if ($LASTEXITCODE -ne 0) { throw "nmake failed" }
            $env:QT_QPA_PLATFORM = "offscreen"
            .\release\tst_corpusbrain.exe -input ..
            if ($LASTEXITCODE -ne 0) { throw "QML tests failed" }
        } finally { Pop-Location }
    }
    if ($Only -eq "all" -or $Only -eq "desktop") {
        New-Item -ItemType Directory -Force desktop\build | Out-Null
        Push-Location desktop\build
        try {
            qmake ..\corpusbrain-desktop.pro
            if ($LASTEXITCODE -ne 0) { throw "qmake failed" }
            nmake /nologo release
            if ($LASTEXITCODE -ne 0) { throw "nmake failed" }
        } finally { Pop-Location }
    }
} finally { Pop-Location }
