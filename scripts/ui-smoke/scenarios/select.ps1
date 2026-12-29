# The open dashboard follows CLI edits without restarting or reloading.
foreach ($action in 'hide','unhide') {
    $cli.Arguments = "$action lab-02 --json"
    $edit = [Diagnostics.Process]::Start($cli)
    $result = $edit.StandardOutput.ReadToEnd() | ConvertFrom-Json
    if (!$edit.WaitForExit(5000) -or $edit.ExitCode -or $result.status -ne 'success') { throw "$action failed" }
    $edit.Dispose()
    Capture $action
}
$y = if ($Mode -eq 'overview') { 155 } else { 360 }
if ((Changes before hide 20 $y 630 75) -lt 50 -or (Changes hide unhide 20 $y 630 75) -lt 50) { throw 'Dashboard did not follow visibility edits' }
# Corner checkboxes appear on hover, then on every card once one is checked.
# Overview picks lab-04 in the first row. Cards picks lab-03 below lab-02.
$pick = if ($Mode -eq 'overview') {
    @{ x = 655; y = 163; gpus = 'lab-04: GPU2 3'; order = 1,0,3,2 }
} else {
    @{ x = 28; y = 571; gpus = 'lab-03: GPU3 4 9 10'; order = 1,0,2,3 }
}
Click-DashboardSpace
$null = Move-Pointer 90 190
Capture hover
Select-FirstCard
$null = Move-Pointer 90 ($pick.y + 30)
Click $pick.x $pick.y
Capture selected
# Smoke builds write copied text here instead of the system clipboard.
$clipboard = "$root\clipboard.txt"
Remove-Item $clipboard -ErrorAction Ignore
Copy-Selection
Capture copied
$copied = Get-Content $clipboard -Raw -ErrorAction Ignore
if ($copied -ne "Available GPU: lab-01: GPU0 1 2 3 4 5 6 7, $($pick.gpus)") { throw "Unexpected clipboard: $copied" }
# Keep both picks across replacement and require a reading that
# could not have come from the old dashboard.
if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Duplicate monitoring session' }
$cli.Arguments = 'daemon restart --json'
$restart = [Diagnostics.Process]::Start($cli)
if (!$restart.WaitForExit(10000) -or $restart.ExitCode) { throw 'Restart failed' }
$restart.Dispose()
$sample = "$root\lab-01.sample"
(Get-Content $sample -Raw).Replace('0, NVIDIA H100, 0,', '0, NVIDIA H100, 90,') | Set-Content $sample -Encoding ASCII
for ($i = 0; $i -lt 12; $i++) {
    Start-Sleep -Milliseconds 250
    Copy-Selection
    $copied = Get-Content $clipboard -Raw -ErrorAction Ignore
    if ($copied -eq "Available GPU: lab-01: GPU1 2 3 4 5 6 7, $($pick.gpus)") { break }
}
Capture restarted
if ($i -eq 12) { throw "Selection or readings lost on restart: $copied" }
Wait-Frames $window 1600
Click 484 752
$cli.Arguments = 'alert list --json'
$list = [Diagnostics.Process]::Start($cli)
$records = ($list.StandardOutput.ReadToEnd() | ConvertFrom-Json).data.alerts
if (!$list.WaitForExit(5000) -or $list.ExitCode -or $records.Count -ne 1 -or
    ($records[0].targets -join ',') -ne "lab-01,$($pick.gpus.Split(':')[0])") { throw 'Expected one alert for both picks' }
$list.Dispose()
Open-FirstCardAlert
Capture selected-conditions
Focus-AlertCondition
Wait-Frames $window 200
foreach ($ch in 'H100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
Confirm-Alert
Wait-Frames $window 400
$list = [Diagnostics.Process]::Start($cli)
$custom = ($list.StandardOutput.ReadToEnd() | ConvertFrom-Json).data.alerts[1]
if (!$list.WaitForExit(5000) -or $list.ExitCode -or $custom.condition.matching.model -ne 'H100' -or
    ($custom.targets -join ',') -ne ($records[0].targets -join ',')) { throw 'Custom alert lost selected hosts' }
$list.Dispose()
# The second pick rides along with lab-01.
$order = Drag-FirstCard
if ($order -ne ($aliases[$pick.order + (4..7)] -join ',')) { throw "Unexpected saved order: $order" }
Send-Input $window 0x100 27 1
Send-Input $window 0x101 27 1
Capture cleared
if ((Changes before selected 400 730 300 40) -lt 50 -or (Changes before cleared 400 730 300 40) -gt 10) { throw 'Selection bar did not show and clear' }
Assert-OriginalBounds
