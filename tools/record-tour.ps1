# Play the scripted tour (every form, answer, palette and page) and screen-record the window.
# Usage: .\tools\record-tour.ps1 -Record $env:TEMP\cb-showcase.db [-Out tour.mp4] [-Seconds 150]
param([Parameter(Mandatory = $true)][string]$Record, [string]$Out = "$env:TEMP\corpusbrain-tour.mp4",
      [int]$Seconds = 150, [int]$Width = 1440, [int]$Height = 900, [switch]$NoCaptions)
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$env:CORPUSBRAIN_TOUR = $(if ($NoCaptions) { "2" } else { "1" })
try {
    & (Join-Path $PSScriptRoot "run-app.ps1") -Record $Record -Demo -NoBuild -Keep -Wait 3 -Width $Width -Height $Height -Shot "$env:TEMP\cb-tour-start.png" | Out-Null
} finally { Remove-Item Env:CORPUSBRAIN_TOUR }
$process = Get-Process corpusbrain-desktop | Select-Object -First 1
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class TourWin {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
"@
[TourWin]::SetProcessDPIAware() | Out-Null
$handle = $process.MainWindowHandle
[TourWin]::SetForegroundWindow($handle) | Out-Null
$rect = New-Object TourWin+RECT
[TourWin]::GetWindowRect($handle, [ref]$rect) | Out-Null
# Park the pointer off the window so no hover cards appear.
[TourWin]::SetCursorPos($rect.L - 40, $rect.B + 40) | Out-Null
# Inside the frame: skip the 1 px border on each side; even sizes for H.264.
$x = $rect.L + 8; $y = $rect.T; $w = ($rect.R - $rect.L - 16) -band -2; $h = ($rect.B - $rect.T - 8) -band -2
# The recording's start in epoch ms, to line the log's step times up with the video.
"$([DateTimeOffset]::Now.ToUnixTimeMilliseconds())" | Out-File -Encoding ascii "$Out.start.txt"
ffmpeg -loglevel error -y -f gdigrab -framerate 60 -offset_x $x -offset_y $y -video_size "${w}x${h}" -draw_mouse 0 -t $Seconds -i desktop `
    -c:v libx264 -preset veryfast -crf 18 -pix_fmt yuv420p -movflags +faststart $Out
Stop-Process -Id $process.Id -Force
Copy-Item "$env:TEMP\cb-app.err" "$Out.log" -Force
Get-Content "$env:TEMP\cb-app.err" | Select-String 'TOUR|qml:|rror' | Select-Object -Last 8 | ForEach-Object { $_.Line }
"wrote $Out ($x,$y ${w}x${h})"
