Wait-Frames $window 1200
Click 199 24
Capture stats
Click 1035 421
Capture calendar
if ((Changes stats calendar 225 175 810 480) -lt 500) { throw 'Daily trend did not open calendar' }
Click 890 522
Capture explorer
if ((Changes calendar explorer 225 175 810 480) -lt 500) { throw 'Model did not open explorer' }
Click 290 298
Capture stats-devices
Click 80 216
Capture fleet
Click 80 257
Capture leaderboard
Click 333 290
Capture stats-person
if ((Changes leaderboard stats-person 225 175 810 480) -lt 500) { throw 'Missing personal statistics' }
Click 80 298
Capture traffic
Click 86 743
Capture storage
# The storage path can wrap to a second line in a worktree.
foreach ($clearY in 254,267) {
    Click 430 $clearY
    Capture reset-confirmation
    if ((Changes storage reset-confirmation 320 80 460 160) -ge 300) { break }
    if ($clearY -eq 267) { throw 'Missing statistics reset confirmation' }
}
Click 640 198
Wait-Frames $window 300
function Read-Usage($truncated) {
    $cli.Arguments = 'stats monitoring --period all --json'
    $query = [Diagnostics.Process]::Start($cli)
    try {
        $reply = $query.StandardOutput.ReadToEnd() | ConvertFrom-Json
        if (!$query.WaitForExit(5000) -or $query.ExitCode) { throw 'Failed: stats monitoring' }
        if ($reply.data.totals.history_truncated -ne $truncated) { throw 'Unexpected history truncation status' }
        $reply.data.lifetime_bytes
    } finally { $query.Dispose() }
}
if ((Read-Usage $true) -lt 128000000) { throw 'Cancel cleared network usage' }
Click 430 $clearY
Wait-Frames $window 300
Click 720 198
Capture statistics-reset
Click 32 110
Open-Settings
Capture general
# Monitoring continues, so another sample may already be saved.
if ((Read-Usage $false) -ge 128000000) { throw 'Network usage did not reset' }
if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Usage reset restarted monitoring' }
Switch-CpuMonitoring
Capture gpu-settings
Switch-GpuMonitoring
Wait-Frames $window 300
if ((Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).monitoring -ne 'gpu_only') { throw 'Last monitor was not locked' }
Close-Settings
Capture gpu-only
Open-Settings
Wait-Frames $window 400
Switch-CpuMonitoring
Wait-Frames $window 400
Switch-GpuMonitoring
Capture cpu-settings
if ((Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).monitoring -ne 'cpu_only') { throw 'GPU did not switch off' }
Close-Settings
Capture cpu-only
if ((Changes gpu-only cpu-only 35 175 950 350) -lt 500) { throw 'Resource view did not follow monitoring' }
Assert-OriginalBounds
