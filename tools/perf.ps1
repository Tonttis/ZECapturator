# Measures how much CPU and memory Rewarp uses, without disturbing whoever is
# using the PC: the app opens off-screen and never takes focus (so it runs
# in its "in the background" mode), settles, is measured, then closes.
#
#   powershell -ExecutionPolicy Bypass -File tools/perf.ps1
#   powershell -ExecutionPolicy Bypass -File tools/perf.ps1 -Tab clips -Secs 30
#   powershell -ExecutionPolicy Bypass -File tools/perf.ps1 -ExePath "$env:LOCALAPPDATA\Programs\ZECapturator\ZECapturator.exe"
#
# Prints CPU as a percentage of one core, working set and thread counts for
# the UI (ZECapturator.exe) and the recorder (ZECapturator-Recorder.exe).
param(
    [string]$ExePath = "",
    [string]$Tab = "",
    [int]$Settle = 8,
    [int]$Secs = 20
)
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$exe = if ($ExePath) { $ExePath } else { Join-Path $root "target\release\ZECapturator.exe" }

Get-Process ZECapturator -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Start-Sleep -Milliseconds 300
$env:REWARP_DEV = "1"
$env:REWARP_DEV_POS = "-6000,40"
$env:REWARP_DEV_TAB = $Tab
Start-Process $exe -WindowStyle Normal
Start-Sleep -Seconds $Settle

function Sample($name) {
    $p = Get-Process $name -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $p) { return $null }
    try { return @{ cpu = $p.TotalProcessorTime.TotalMilliseconds; ws = $p.WorkingSet64; th = $p.Threads.Count } } catch { return $null }
}
$names = "zecapturator", "zecapturator-recorder"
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
Get-Process rewarp -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
