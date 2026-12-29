Assert-OneActivationRequest $window 'first tray click after login'
Show-FromTray
Wait-Frames $window 600
Assert-OneActivationRequest $window 'second tray click after login'
Open-Settings
Capture general
Switch-Login
Capture enabled
if ((Get-Content "$root\login" -Encoding UTF8) -ne ('"' + $start.FileName + '" --autostart')) { throw 'Wrong login command' }
Switch-Login
Capture disabled
if (Test-Path "$root\login") { throw 'Cannot disable login independently' }
if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Duplicate monitoring' }
Switch-Login
Capture reenabled
if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) { throw 'Login kept the GUI open' }
if (!(Test-Path "$root\login")) { throw 'Closing the GUI disabled login' }
