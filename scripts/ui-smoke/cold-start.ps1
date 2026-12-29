for ($i=0; $i -lt 100 -and !(Test-Path "$root\idle"); $i++) { Start-Sleep -Milliseconds 50 }
Start-Sleep -Milliseconds 800
if ((Test-Path "$root\peek.shown") -or [Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero) -ne [IntPtr]::Zero) { throw 'Early release flashed Peek' }
Set-Content "$root\clock" 60 -Encoding ASCII
if (!$p.WaitForExit(5000) -or $p.ExitCode) { throw 'Cancelled cold Peek left a resident GUI' }
$p.Dispose()
# The modifier can already be up by the time the GUI subscribes.
Set-Content "$root\modifier-up" 1
$p = Start-ColdPeek
for ($i=0; $i -lt 50; $i++) {
    $peek = [Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero)
    if ($peek -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 100
}
if ($peek -eq [IntPtr]::Zero -or !(Test-Path "$root\peek.shown")) { throw 'Cold Peek missing' }
Wait-Frames $peek 850
$window = $peek
$shots = "$root\screenshots"
$dpi = [Shot]::GetDpiForWindow($peek) / 96.0
Save-Frame $peek "$shots\cold.png"
if ($Mode -eq 'overview') {
    $null = Move-InPeek 166 66
    Capture preview
    if ((Changes cold preview 130 190 200 80) -lt 100) { throw 'Note preview missing before release' }
}
Click-InPeek 60 66
Capture opened
if ((Changes cold opened 700 240 500 150) -lt 300) { throw 'Peek did not open the detail' }
Show-FromTray '--release'
Remove-Item "$root\modifier-up"
Wait-Frames $peek 650
if ([Shot]::IsWindowVisible($peek) -or (Test-Path "$root\activations.txt")) { throw 'Cold Peek remained visible or requested focus' }
Set-Content "$root\clock" 119 -Encoding ASCII
Start-Sleep -Milliseconds 150
Show-FromTray '--press'
Wait-Frames $peek 850
Set-Content "$root\clock" 120 -Encoding ASCII
Capture warm
if ($p.HasExited -or ![Shot]::IsWindowVisible($peek) -or (Get-Content "$root\gui.pid") -ne $p.Id) { throw 'Peek did not reuse the window and process' }
if ((Changes cold warm 200 160 1000 250) -gt 50) { throw 'Warm Peek did not start at the cards' }
Edit-PeekNote 'X'
Capture editing
Show-FromTray '--release'
Wait-Frames $peek 650
Set-Content "$root\clock" 179 -Encoding ASCII
if ($p.WaitForExit(200)) { throw 'Repeat Peek did not reset expiry' }
Set-Content "$root\clock" 180 -Encoding ASCII
if (!$p.WaitForExit(5000) -or $p.ExitCode) { throw 'Idle GUI did not exit' }
$saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
if ($saved.text -ne ($notes['lab-01'].text + 'X')) { throw 'Expiry lost the note draft' }
$p.Dispose()
$p = Start-ColdPeek
Start-Sleep -Milliseconds 200
$window = [Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero)
Capture fresh
if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'GUI churn restarted monitoring' }
Edit-PeekNote 'Y'
$lock = [IO.File]::OpenRead("$root\Fleetop\layout.json")
try {
    Show-FromTray '--release'
    Wait-Frames $window 650
    Set-Content "$root\clock" 240 -Encoding ASCII
    if ($p.WaitForExit(500)) { throw 'Expiry discarded an unsaved draft' }
} finally { $lock.Dispose() }
Show-FromTray '--press'
Wait-Frames $window 850
Capture retry
Show-FromTray '--release'
Show-FromTray '--press'
Wait-Frames $window 650
Set-Content "$root\clock" 300 -Encoding ASCII
