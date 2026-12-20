# Opens the debug build on a given screen, captures it, and closes it again.
# The window is placed off-screen and never takes focus, so this is safe to
# run while someone is using the PC. Needs the dev daemon running (it is
# started automatically the first time, which asks for admin rights).
#
#   powershell -ExecutionPolicy Bypass -File tools/shot.ps1 -Out home.png
#   powershell -ExecutionPolicy Bypass -File tools/shot.ps1 -Out s.png -Tab settings -Settings storage
#   powershell -ExecutionPolicy Bypass -File tools/shot.ps1 -Out c.png -Clip 0
#
# See src/dev.rs for what each option does.
param(
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Tab = "",
    [string]$Settings = "",
    [string]$View = "",
    [int]$Clip = -1,
    [int]$Setup = -1,
    [string]$Popout = "",
    [switch]$Editor,
    [switch]$Hud,
    [switch]$Trim,
    [string]$Hover = "",
    [string]$Size = "",
    [string]$Full = "",
    [string]$Motion = "",
    [string]$Toast = "",
    [switch]$Zoom,
    [string]$Script = "",
    [switch]$Release,
    [string]$ExePath = "",
    [switch]$Max,
    [int]$Wait = 6
)
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$exe = Join-Path $root ($(if ($Release) { "target\release\rewind.exe" } else { "target\debug\rewind.exe" }))
if ($ExePath) { $exe = $ExePath }
# A private copy: the daemon accepts this name from any folder, and the
# user's own Rewind window is left alone.
$copy = Join-Path $env:TEMP "rewind-shot\rewind-setup.exe"
New-Item -ItemType Directory -Force (Split-Path $copy) | Out-Null
$name = "rewind-setup"
Get-Process $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $copy } | Stop-Process -Force
for ($i = 0; $i -lt 20; $i++) {
    try { Copy-Item $exe $copy -Force -ErrorAction Stop; break } catch { Start-Sleep -Milliseconds 250 }
}
$exe = $copy


$env:REWIND_DEV = "1"
$env:REWIND_DEV_POS = "100,4000"
$env:REWIND_DEV_TAB = $Tab
$env:REWIND_DEV_SETTINGS = $Settings
$env:REWIND_DEV_VIEW = $View
$env:REWIND_DEV_CLIP = if ($Clip -ge 0) { "$Clip" } else { "" }
$env:REWIND_DEV_POPOUT = $Popout
$env:REWIND_DEV_MAX = if ($Max) { "1" } else { "" }
$env:REWIND_DEV_SETUP = if ($Setup -ge 0) { "$Setup" } else { "" }
$env:REWIND_DEV_EDITOR = if ($Editor) { "1" } else { "" }
$env:REWIND_DEV_HOVER = $Hover
$env:REWIND_DEV_SIZE = $Size
$env:REWIND_DEV_FULL = $Full
$env:REWIND_DEV_MOTION = $Motion
$env:REWIND_DEV_TOAST = $Toast
$env:REWIND_DEV_INPUT = $Script
$env:REWIND_DEV_ZOOM = if ($Zoom) { "1" } else { "" }
$env:REWIND_DEV_TRIM = if ($Trim) { "1" } else { "" }
$env:REWIND_DEV_HUD = if ($Hud) { "1" } else { "" }
Start-Process $exe -WindowStyle Normal
Start-Sleep -Seconds $Wait

& (Join-Path $PSScriptRoot "screenshot.ps1") -Out $Out -ProcessPath $exe
Get-Process $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
