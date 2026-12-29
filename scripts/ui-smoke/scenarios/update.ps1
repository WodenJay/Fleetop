Open-FirstCardAlert
Wait-Frames $window 400
Focus-AlertCondition
Wait-Frames $window 200
foreach ($ch in 'H100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
Capture draft
Set-Content "$root\update.ready" 'verified' -Encoding ASCII
if (!$process.WaitForExit(10000) -or $process.ExitCode) { throw 'Update did not close the desktop' }
$session = Get-Content "$root\update-session.json" -Raw | ConvertFrom-Json
if ($session.dialog.Alert[1][1] -ne 'H100') { throw 'Missing alert draft' }
Remove-Item "$root\update.ready"
$restored = [Diagnostics.Process]::Start($start)
try {
    for ($i=0; $i -lt 75 -and $restored.MainWindowHandle -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $restored.Refresh() }
    $window = $restored.MainWindowHandle
    Wait-Frames $window 1500
    Capture resumed
    # Compare the title and typed value, not the focused field's border.
    if ((Changes filtered resumed 350 95 360 55) -lt 150 -or (Changes draft resumed 350 249 100 18) -gt 10) { throw 'Update lost the open dialog' }
    Send-Input $window 0x100 27 1
    Send-Input $window 0x101 27 1
    Capture restored
    if (((Get-Bounds $window)[2..3] -join ',') -ne ($before[2..3] -join ',')) { throw 'Update lost window size' }
    if (Test-Path "$root\update-session.json") { throw 'Session was not consumed' }
    if ((Changes before filtered 50 180 400 170) -lt 150 -or (Changes filtered restored 50 180 400 170) -gt 50) { throw 'Update lost search results' }
} finally {
    if (!$restored.HasExited -and (!$restored.CloseMainWindow() -or !$restored.WaitForExit(5000))) { $restored.Kill() }
    $restored.Dispose()
}
