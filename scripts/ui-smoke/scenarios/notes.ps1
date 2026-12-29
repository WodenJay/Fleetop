$x,$y = Get-FirstNotePosition
Open-Search
Capture expanded
foreach ($ch in 'lab'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
Capture filtered
if ($Mode -eq 'overview') {
    $frame = [Drawing.Bitmap]::new("$shots\filtered.png")
    try {
        $fill = $frame.GetPixel([int]($x*$dpi), [int]($y*$dpi))
        if ($fill.R - $fill.B -lt 25) { throw 'Expected yellow note button before hover' }
    } finally { $frame.Dispose() }
}
$null = Move-Pointer $x $y
Capture hover
foreach ($key in 27,13,0) {
    Click $x $y
    Capture "edit-$key"
    Send-Input $window 0x102 ([int][char]'X') 1
    if ($key) {
        Send-Input $window 0x100 $key 1
        Send-Input $window 0x101 $key 1
    } else { Click-DashboardSpace }
    Capture "closed-$key"
    $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
    $expected = $notes['lab-01'].text + @{27='';13='X';0='XX'}[$key]
    if ($saved.text -ne $expected) { throw "Unexpected note after key ${key}: $($saved.text)" }
}
foreach ($choice in 'latest','draft') {
    Click $x $y
    Wait-Frames $window 450
    Send-Input $window 0x102 ([int][char]'Y') 1
    $cli.Arguments = "note set lab-01 external-$choice --json"
    $write = [Diagnostics.Process]::Start($cli)
    if (!$write.WaitForExit(5000) -or $write.ExitCode) { throw "CLI write failed: $($write.StandardOutput.ReadToEnd())" }
    $write.Dispose()
    Wait-Frames $window 650
    Click-DashboardSpace
    Capture "conflict-$choice"
    $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
    if ($saved.text -ne "external-$choice") { throw 'Automatic save overwrote the CLI note' }
    if ($choice -eq 'latest') {
        Send-Input $window 0x10 0 0
        Wait-Frames $window 300
        if ($process.HasExited) { throw 'Closing lost a pending draft' }
        Click 575 501
    } else { Click 670 491 }
    Capture "resolved-$choice"
    $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
    $expected = if ($choice -eq 'latest') { 'external-latest' } else { 'external-latestY' }
    if ($saved.text -ne $expected) { throw "Unexpected $choice resolution: $($saved.text)" }
}
Click $x $y
Wait-Frames $window 450
Send-Input $window 0x102 ([int][char]'Z') 1
# Prevent replacement until the draft has survived a failed close.
$file = [IO.File]::OpenRead("$root\Fleetop\layout.json")
try {
    Send-Input $window 0x10 0 0
    Capture failed-close
    if ($process.HasExited) { throw 'Failed save closed the window' }
} finally { $file.Dispose() }
Click 680 491
Capture retried
$saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
if ($saved.text -ne 'external-latestYZ') { throw "Retry lost draft: $($saved.text)" }
Click $x $y
Wait-Frames $window 450
Send-Input $window 0x102 ([int][char]'Q') 1
Save-Frame $window "$shots\unfinished.png"
if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000) -or $process.ExitCode) { throw 'Could not exit with an unfinished note' }
$saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
if ($saved.text -ne 'external-latestYZQ') { throw 'Closing lost the last edit' }
