Assert-OneActivationRequest $window 'startup'
Open-Search
Wait-Frames $window 450
foreach ($ch in 'lab-01'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
Capture filtered
$cli.Arguments = 'status lab-01 --json --watch --count 5'
$watch = [Diagnostics.Process]::Start($cli)
try {
    $first = $watch.StandardOutput.ReadLineAsync()
    if (!$first.Wait(5000) -or ($first.Result | ConvertFrom-Json).data.servers[0].devices.Count -ne 8) { throw 'Watch did not start' }
    if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000) -or $process.ExitCode) { throw 'Closing did not exit the GUI cleanly' }
    Copy-Item "$root\lab-04.sample" "$root\lab-01.sample" -Force
    $tail = $watch.StandardOutput.ReadToEndAsync()
    if (!$watch.WaitForExit(8000) -or $watch.ExitCode) { throw 'Watch interrupted by close' }
    $last = ($tail.Result.Trim() -split "`n")[-1] | ConvertFrom-Json
    if ($last.data.servers[0].devices.Count -ne 4) { throw 'Watch missed the new sample' }
} finally {
    if (!$watch.HasExited) { $watch.Kill() }
    $watch.Dispose()
}
Show-FromTray
for ($i=0; $i -lt 50 -and (Get-Content "$root\gui.pid") -eq $process.Id; $i++) { Start-Sleep -Milliseconds 100 }
$restored = Get-FixtureGui
try {
    for ($i=0; $i -lt 50 -and $restored.MainWindowHandle -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $restored.Refresh() }
    $window = $restored.MainWindowHandle
    Capture restored
    Assert-OneActivationRequest $window 'tray launch'
    if ((Changes filtered restored 260 160 700 280) -lt 200) { throw 'Search survived a fresh session' }
    if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Collector restarted' }
    if (!([Diagnostics.Process]::Start($start)).WaitForExit(5000)) { throw 'Relaunch did not exit' }
    Wait-Frames $window 500
    Assert-OneActivationRequest $window 'relaunch'
    Show-FromTray '--press'
    Start-Sleep -Milliseconds 900
    $peek = [Shot]::OtherVisibleWindow($restored.Id, $window)
    if ($peek -eq [IntPtr]::Zero) { throw 'Missing Peek before tray Exit' }
    Save-Frame $peek "$shots\before-exit.png"
    Show-FromTray '--release'
    Wait-Frames $peek 650
    if ([Shot]::IsWindowVisible($peek) -or $restored.HasExited) { throw 'Expected warm Peek' }
    Show-FromTray '--stop'
    if (!$restored.WaitForExit(5000) -or $restored.ExitCode) { throw 'Tray Exit left the GUI running' }
} finally {
    if (!$restored.HasExited -and (!$restored.CloseMainWindow() -or !$restored.WaitForExit(5000))) { $restored.Kill() }
    $restored.Dispose()
}
