# Captures the ZECapturator window to a PNG, for checking UI changes.
#
#   powershell -ExecutionPolicy Bypass -File tools/screenshot.ps1 -Out shot.png
#
# -ProcessPath picks which ZECapturator.exe to capture (defaults to this repo's
# debug build). Works even if the window is behind other windows.
param(
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$ProcessPath = ""
)
if (-not $ProcessPath) { $ProcessPath = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) "..\target\debug\ZECapturator.exe" }

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class RwShot {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[RwShot]::SetProcessDPIAware() | Out-Null

$full = [System.IO.Path]::GetFullPath($ProcessPath)
$proc = Get-Process ([System.IO.Path]::GetFileNameWithoutExtension($full)) -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ([System.IO.Path]::GetFullPath($_.Path) -eq $full) -and $_.MainWindowHandle -ne 0 } |
    Select-Object -First 1
if (-not $proc) { Write-Error "No visible window for $full"; exit 1 }

$h = $proc.MainWindowHandle
$r = New-Object RwShot+RECT
[RwShot]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.R - $r.L; $hgt = $r.B - $r.T
$bmp = New-Object System.Drawing.Bitmap $w, $hgt, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
$g = [System.Drawing.Graphics]::FromImage($bmp)
# Now and then the GPU hands back an all-black picture: try again.
for ($try = 0; $try -lt 5; $try++) {
    $hdc = $g.GetHdc()
    # 2 = PW_RENDERFULLCONTENT, needed for GPU-rendered windows.
    [RwShot]::PrintWindow($h, $hdc, 2) | Out-Null
    $g.ReleaseHdc($hdc)
    $lit = $false
    for ($x = 8; $x -lt $w -and -not $lit; $x += 16) {
        for ($y = 8; $y -lt $hgt; $y += 16) { if ($bmp.GetPixel($x, $y).R -gt 24) { $lit = $true; break } }
    }
    if ($lit) { break }
    Start-Sleep -Milliseconds 400
}
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "Saved $Out ($w x $hgt)"
