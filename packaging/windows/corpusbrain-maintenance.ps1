param(
    [string]$InstallDir = (Split-Path -Parent $MyInvocation.MyCommand.Path)
)
$ErrorActionPreference = "Stop"

$today = [DateTime]::Today
$yesterday = $today.AddDays(-1)
$todayStart = [DateTimeOffset]::new($today).ToUnixTimeSeconds()
$prevStart = [DateTimeOffset]::new($yesterday).ToUnixTimeSeconds()
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()

& (Join-Path $InstallDir "corpusbrain.exe") --default-record --daily-maintenance $prevStart $todayStart $now
