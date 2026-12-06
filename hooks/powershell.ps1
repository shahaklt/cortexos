# Opt-in PowerShell live command hook for cortexos (Windows 10 2004+ / Windows 11).
# Dot-source from $PROFILE after setting $env:CORTEXOS_BIN (and optional $env:CORTEXOS_DB).

if (-not (Get-Variable -Name _CortexOSOriginalPrompt -Scope Global -ErrorAction SilentlyContinue)) {
    $global:_CortexOSOriginalPrompt = $function:prompt
    $global:_CortexOSLastHistoryId = 0
}

function global:prompt {
    $lastSuccess = $?
    $lastExit = if ($null -ne $LASTEXITCODE) { $LASTEXITCODE } elseif ($lastSuccess) { 0 } else { 1 }
    try {
        $entry = Get-History -Count 1 -ErrorAction SilentlyContinue
        if ($entry -and $entry.Id -ne $global:_CortexOSLastHistoryId) {
            $global:_CortexOSLastHistoryId = $entry.Id
            $bin = if ($env:CORTEXOS_BIN) { $env:CORTEXOS_BIN } else { "cortexos.exe" }
            $dbArg = if ($env:CORTEXOS_DB) { $env:CORTEXOS_DB } else { "--default-record" }
            $startSec = [DateTimeOffset]::new($entry.StartExecutionTime).ToUnixTimeSeconds()
            $endSec = [DateTimeOffset]::new($entry.EndExecutionTime).ToUnixTimeSeconds()
            $cwd = (Get-Location).ProviderPath
            # On a failure, cortexos prints how the same failure was fixed before (if it was).
            $hint = $entry.CommandLine | & $bin $dbArg --capture-shell $lastExit $cwd $startSec $endSec 2>$null
            if ($hint) { Write-Host $hint -ForegroundColor DarkGray }
        }
    } catch {
        # Never interrupt the interactive prompt if capture fails or is paused.
    }
    if ($global:_CortexOSOriginalPrompt) {
        & $global:_CortexOSOriginalPrompt
    } else {
        "PS $($executionContext.SessionState.Path.CurrentLocation)> "
    }
}
