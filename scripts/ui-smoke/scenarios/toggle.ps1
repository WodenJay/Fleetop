Assert-OneActivationRequest $window 'cold Toggle'
Open-Settings
Capture general
Click 922 367
Capture recording
Show-FromTray '--press'
Wait-Frames $window 250
if (Test-Path "$root\activations.txt") { throw 'Shortcut was active during recording' }
Send-Input $window 0x100 27 1
Send-Input $window 0x101 27 1
Wait-Frames $window 250
foreach ($state in 'inactive','minimized') {
    Set-Content "$root\foreground.txt" $state -Encoding ASCII
    Show-FromTray '--press'
    Wait-Frames $window 600
    Assert-OneActivationRequest $window $state
}
Set-Content "$root\foreground.txt" focused -Encoding ASCII
Show-FromTray '--press'
if (!$process.WaitForExit(5000) -or $process.ExitCode) { throw 'Focused Toggle did not exit the GUI' }
