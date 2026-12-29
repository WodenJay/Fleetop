Assert-OneActivationRequest $window 'Keep peek after idle expiry'
Click 688 512
Wait-Frames $window 500
$saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
if ($saved.text -ne ($notes['lab-01'].text + 'XY')) { throw 'Failed to recover the draft' }
if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) { throw 'Main window retained after close' }
