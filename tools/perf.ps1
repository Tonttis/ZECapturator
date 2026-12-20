# Measures how much CPU and memory Rewind uses, without disturbing whoever is
# using the PC: the app opens off-screen and never takes focus (so it runs
# in its "in the background" mode), settles, is measured, then closes.
#
#   powershell -ExecutionPolicy Bypass -File tools/perf.ps1
#   powershell -ExecutionPolicy Bypass -File tools/perf.ps1 -Tab clips -Secs 30
#   powershell -ExecutionPolicy Bypass -File tools/perf.ps1 -ExePath "$env:LOCALAPPDATA\Programs\Rewind\rewind.exe"
#
# Prints CPU as a percentage of one core, working set and thread counts for
# the UI (rewind.exe) and the capture daemon (rewind-daemon.exe).
param(
    [string]$ExePath = "",
    [string]$Tab = "",
    [int]$Settle = 8,
    [int]$Secs = 20
)
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$exe = if ($ExePath) { $ExePath } else { Join-Path $root "target\release\rewind.exe" }

Get-Process rewind -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Start-Sleep -Milliseconds 300
$env:REWIND_DEV = "1"
$env:REWIND_DEV_POS = "-6000,40"
$env:REWIND_DEV_TAB = $Tab
Start-Process $exe -WindowStyle Normal
Start-Sleep -Seconds $Settle

function Sample($name) {
    $p = Get-Process $name -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $p) { return $null }
    try { return @{ cpu = $p.TotalProcessorTime.TotalMilliseconds; ws = $p.WorkingSet64; th = $p.Threads.Count } } catch { return $null }
}
$names = "rewind", "rewind-daemon"
$before = @{}
foreach ($n in $names) { $before[$n] = Sample $n }
Start-Sleep -Seconds $Secs
foreach ($n in $names) {
    $a = $before[$n]; $b = Sample $n
    if ($a -and $b) {
        "{0,-14} {1,6:N2}% of one core   {2,6:N0} MB   {3} threads" -f $n, (($b.cpu - $a.cpu) / ($Secs * 10)), ($b.ws / 1MB), $b.th
    } else {
        "{0,-14} not readable (not running, or elevated)" -f $n
    }
}
Get-Process rewind -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
