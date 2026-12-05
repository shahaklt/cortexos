# Capture a top-level window by process id to a PNG (developer screenshots for viz review).
# -Width/-Height resize the window's client area first (logical pixels at 100% scaling).
param([Parameter(Mandatory = $true)][int]$ProcessId, [Parameter(Mandatory = $true)][string]$Out,
      [int]$Width = 0, [int]$Height = 0, [int]$Settle = 2)
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class ShotWin {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hgt, bool repaint);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[ShotWin]::SetProcessDPIAware() | Out-Null
$handle = (Get-Process -Id $ProcessId).MainWindowHandle
if ($handle -eq [IntPtr]::Zero) { throw "Process $ProcessId has no main window." }
$rect = New-Object ShotWin+RECT
if ($Width -gt 0 -and $Height -gt 0) {
    $client = New-Object ShotWin+RECT
    [ShotWin]::GetWindowRect($handle, [ref]$rect) | Out-Null
    [ShotWin]::GetClientRect($handle, [ref]$client) | Out-Null
    # Add the frame so the client area is exactly Width x Height.
    $frameW = ($rect.R - $rect.L) - ($client.R - $client.L)
    $frameH = ($rect.B - $rect.T) - ($client.B - $client.T)
    [ShotWin]::MoveWindow($handle, 40, 40, $Width + $frameW, $Height + $frameH, $true) | Out-Null
    Start-Sleep $Settle
}
[ShotWin]::GetWindowRect($handle, [ref]$rect) | Out-Null
$bitmap = New-Object System.Drawing.Bitmap ($rect.R - $rect.L), ($rect.B - $rect.T)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$dc = $graphics.GetHdc()
# PW_RENDERFULLCONTENT (2) captures GPU-composited content.
[ShotWin]::PrintWindow($handle, $dc, 2) | Out-Null
$graphics.ReleaseHdc($dc)
$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose(); $bitmap.Dispose()
