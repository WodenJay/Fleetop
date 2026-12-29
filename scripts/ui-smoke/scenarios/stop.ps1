$x,$y = Get-FirstNotePosition
Click $x $y
Wait-Frames $window 450
Send-Input $window 0x102 ([int][char]'Q') 1
Capture unfinished
$cli.Arguments = 'daemon stop'
$stop = [Diagnostics.Process]::Start($cli)
if (!$stop.WaitForExit(5000) -or $stop.ExitCode) { throw 'Daemon stop failed' }
if (!$process.WaitForExit(5000) -or $process.ExitCode) { throw 'Daemon stop left the GUI running' }
$saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
if ($saved.text -ne ($notes['lab-01'].text + 'Q')) { throw 'Stopping lost the last edit' }
