Click 78 199
[void](Move-Pointer 500 400)
Capture detail
$point = ([int](($before[1]+400*$dpi)) -shl 16) + [int]($before[0]+500*$dpi)
Send-Input $window 0x20a (-1200 -shl 16) $point
Capture processes
Click 500 637
Capture expanded
Click 990 697
Capture filtered
$cli.Arguments = 'ps lab-01 --all --wide --json'
$query = [Diagnostics.Process]::Start($cli)
try {
    $output = $query.StandardOutput.ReadToEndAsync()
    if (!$query.WaitForExit(5000)) { throw 'Process query timed out' }
    $jobs = ($output.Result | ConvertFrom-Json).data.jobs
    $shared = $jobs | Where-Object pid -eq 42
    $ignored = $jobs | Where-Object ignored
    if ($query.ExitCode -ne 3 -or $jobs.Count -ne 2 -or $shared.devices.Count -ne 2 -or
        $ignored.pid -ne 43 -or $ignored.program -ne 'Xorg' -or $ignored.memory_mib -ne 8192 -or
        $shared.command -or $ignored.command -or $output.Result -match 'train\.py|command_hash') {
        throw 'CLI did not match the shared and ignored jobs shown in the GUI'
    }
} finally {
    if (!$query.HasExited) { $query.Kill(); $query.WaitForExit() }
    $query.Dispose()
}
Click 560 590
Capture show-ignored
Click 390 590
Capture ignored
Click 1010 672
Capture unignored
$layout = Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json
if ($layout.ignored.'lab-01') { throw 'Unignore did not remove the rule' }
Send-Input $window 0x100 27 1
Send-Input $window 0x101 27 1
Save-Window $process 440 "$shots\narrow.png"
Show-FromTray '--press'
Start-Sleep -Milliseconds 600
$peek = [Shot]::OtherVisibleWindow($process.Id, $window)
if ($peek -eq [IntPtr]::Zero) { throw 'Peek window missing' }
Wait-Frames $peek 650
Save-Frame $peek "$shots\peek.png"
Show-FromTray '--release'
Wait-Frames $peek 650
Show-FromTray
Start-Sleep -Milliseconds 600
$process.Refresh()
$window = $process.MainWindowHandle
Save-Window $process 1100 "$shots\restored.png"
