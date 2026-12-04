# Opt-in PowerShell live command hook for corpusbrain (Windows 10 2004+ / Windows 11).
# Dot-source from $PROFILE after setting $env:CORPUSBRAIN_BIN (and optional $env:CORPUSBRAIN_DB).

if (-not (Get-Variable -Name _CorpusbrainOriginalPrompt -Scope Global -ErrorAction SilentlyContinue)) {
    $global:_CorpusbrainOriginalPrompt = $function:prompt
    $global:_CorpusbrainLastHistoryId = 0
}

function global:prompt {
    $lastSuccess = $?
    $lastExit = if ($null -ne $LASTEXITCODE) { $LASTEXITCODE } elseif ($lastSuccess) { 0 } else { 1 }
    try {
        $entry = Get-History -Count 1 -ErrorAction SilentlyContinue
        if ($entry -and $entry.Id -ne $global:_CorpusbrainLastHistoryId) {
            $global:_CorpusbrainLastHistoryId = $entry.Id
            $bin = if ($env:CORPUSBRAIN_BIN) { $env:CORPUSBRAIN_BIN } else { "corpusbrain.exe" }
            $dbArg = if ($env:CORPUSBRAIN_DB) { $env:CORPUSBRAIN_DB } else { "--default-record" }
            $startSec = [DateTimeOffset]::new($entry.StartExecutionTime).ToUnixTimeSeconds()
            $endSec = [DateTimeOffset]::new($entry.EndExecutionTime).ToUnixTimeSeconds()
            $cwd = (Get-Location).ProviderPath
            $entry.CommandLine | & $bin $dbArg --capture-shell $lastExit $cwd $startSec $endSec 2>$null
        }
    } catch {
        # Never interrupt the interactive prompt if capture fails or is paused.
    }
    if ($global:_CorpusbrainOriginalPrompt) {
        & $global:_CorpusbrainOriginalPrompt
    } else {
        "PS $($executionContext.SessionState.Path.CurrentLocation)> "
    }
}
