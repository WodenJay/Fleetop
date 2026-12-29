function Alert-Command($arguments) {
    $cli.Arguments = "alert $arguments --json"
    $query = [Diagnostics.Process]::Start($cli)
    $reply = $query.StandardOutput.ReadToEnd() | ConvertFrom-Json
    if (!$query.WaitForExit(5000) -or $query.ExitCode) { throw "Failed: alert $arguments" }
    $query.Dispose()
    $reply.data
}
# lab-02 stays busy, so the reminder must remain armed until canceled.
if ($Mode -eq 'overview') { $x = 395; $y = 200 } else { $x = 110; $y = 425 }
foreach ($state in 'armed','canceled') {
    $point = Move-Pointer $x $y
    Send-Input $window 0x204 2 $point
    Send-Input $window 0x205 0 $point
    Capture "menu-$state"
    Click ($x+60) ($y+73)
    Capture $state
    $alerts = (Alert-Command list).alerts
    if ($state -eq 'armed') {
        if ($alerts[0].targets[0] -ne 'lab-02' -or $alerts[0].state -ne 'waiting') { throw 'Desktop alert missing' }
        $null = Alert-Command "remove $($alerts[0].id)"
        if ((Alert-Command list).alerts.Count) { throw 'CLI cancellation failed' }
        $null = Alert-Command 'add lab-02'
        Wait-Frames $window 400
    } elseif ($alerts.Count) { throw 'Desktop cancellation failed' }
}
$point = Move-Pointer $x $y
Send-Input $window 0x204 2 $point
Send-Input $window 0x205 0 $point
Wait-Frames $window 300
Click ($x+60) ($y+101)
Capture conditions
foreach ($field in @(@(197,'nvidia'),@(259,'H100'),@(321,'4'),@(383,'64GiB'))) {
    Click 550 $field[0]
    Wait-Frames $window 200
    foreach ($ch in $field[1].ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
}
Capture filled
Confirm-Alert
Wait-Frames $window 400
$custom = (Alert-Command list).alerts[0]
$match = $custom.condition.matching
if ($match.vendor -ne 'nvidia' -or $match.model -ne 'H100' -or $match.min_count -ne 4 -or $match.min_memory_mib -ne 65536) { throw 'Missing custom alert conditions' }
$null = Alert-Command "remove $($custom.id)"
Open-Settings
Wait-Frames $window 400
Click 80 258
Capture empty
$null = Alert-Command 'add lab-02'
Capture waiting
Click 1035 248
Capture canceled-by-id
if ((Alert-Command list).alerts.Count) { throw 'Desktop did not cancel waiting alert' }
$added = Alert-Command 'add lab-01 --vendor nvidia --model H100 --min-count 4 --min-memory 64GiB'
Wait-Frames $window 2500
Capture triggered
$completed = (Alert-Command list).alerts[0]
if ($completed.id -ne $added.id -or $completed.triggered.alias -ne 'lab-01') { throw 'Missing completed alert' }
if ((Changes empty triggered 270 200 800 320) -lt 100) { throw 'Alert list did not update' }
Click 1035 248
Capture deleted
if ((Alert-Command list).alerts.Count) { throw 'Desktop did not delete completed alert' }
Click 355 263
Capture scopes
Click 355 298
Capture fleet-dialog
Confirm-Alert
Capture fleet-alert
if ((Alert-Command list).alerts[0].targets -ne 'all_visible') { throw 'Desktop fleet alert missing' }
Assert-OriginalBounds
