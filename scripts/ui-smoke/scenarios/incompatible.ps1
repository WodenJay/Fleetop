$marker = "$root\incompatible"
Set-Content $marker '2.0.0' -Encoding ASCII
try {
    $cli.Arguments = 'daemon restart --json'
    $restart = [Diagnostics.Process]::Start($cli)
    try {
        if (!$restart.WaitForExit(10000) -or $restart.ExitCode) { throw 'Restart failed' }
    } finally { $restart.Dispose() }
    Wait-Frames $window 1200
    Capture running
    if ((Changes before running 355 310 390 240) -lt 500) { throw 'Expected update prompt on reconnect' }
    if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) { throw 'Could not quit old desktop' }
    # A newer desktop may have written a layout the old one cannot parse.
    Set-Content "$root\Fleetop\layout.json" '{"scale":{}}' -Encoding ASCII
    $cold = [Diagnostics.Process]::Start($start)
    try {
        for ($i=0; $i -lt 75 -and !$cold.MainWindowHandle.ToInt64(); $i++) { Start-Sleep -Milliseconds 100; $cold.Refresh() }
        Save-Window $cold 1100 "$shots\startup.png"
        if ((Changes running startup 355 310 390 240) -lt 500) { throw 'Expected separate startup prompt' }
    } finally {
        if (!$cold.HasExited -and (!$cold.CloseMainWindow() -or !$cold.WaitForExit(5000))) { $cold.Kill() }
        $cold.Dispose()
    }
} finally { Remove-Item $marker }
