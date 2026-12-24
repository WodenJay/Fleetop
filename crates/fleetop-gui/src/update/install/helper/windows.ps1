$ErrorActionPreference = 'Stop'
$work = $env:FLEETOP_WORK
$target = $env:FLEETOP_TARGET
$next = [IO.Path]::Combine($work, 'fleetop-gui.exe')
$backup = [IO.Path]::Combine($work, 'previous.exe')
$ready = [IO.Path]::Combine($work, 'ready')
# Antivirus scanners can hold a new or just closed executable for a moment.
function Invoke-Retry([scriptblock]$action) {
    for ($i = 0; ; $i++) {
        try { return & $action }
        catch {
            if ($i -ge 20) { throw }
            Start-Sleep -Milliseconds 250
        }
    }
}
$old = [Diagnostics.Process]::GetProcessById([int]$env:FLEETOP_PARENT)
# Pin the process handle before acknowledging startup. Never look up the PID again.
$null = $old.Handle
$gate = [IO.File]::Open($env:FLEETOP_GATE, 'OpenOrCreate', 'ReadWrite', 'ReadWrite')
$gate.Lock(0, 1)
try {
    [IO.File]::WriteAllText([IO.Path]::Combine($work, 'waiting'), '')
    if ([Console]::ReadLine() -ne 'install') { exit 1 }
    if (!$old.WaitForExit(5000)) {
        $old.Kill()
        $old.WaitForExit()
    }
    $env:FLEETOP_RESTART_DIR = [IO.Path]::GetFileName($work)
    $env:FLEETOP_PARENT = $env:FLEETOP_WORK = $env:FLEETOP_TARGET = $env:FLEETOP_GATE = $null
    try {
        [IO.File]::Copy($target, $backup)
        # Fail here, while the original is still whole, if it cannot be written.
        Invoke-Retry { [IO.File]::Open($target, 'Open', 'ReadWrite', 'None').Dispose() }
        # Overwrite the file instead of swapping it: Explorer takes a swapped file for a
        # new one and moves its icon to the next free spot.
        $changed = $true
        Invoke-Retry { [IO.File]::Copy($next, $target, $true) }
        $app = [Diagnostics.Process]::Start($target)
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while (![IO.File]::Exists($ready)) {
            if ($app.WaitForExit(100)) { throw 'New app exited before opening a window' }
            if ($timer.Elapsed.TotalSeconds -ge 45) {
                $app.Kill()
                $app.WaitForExit()
                throw 'New app timed out'
            }
        }
    } catch {
        $env:FLEETOP_UPDATE_ERROR = $_.Exception.Message
        # A failure here ends the script and leaves the backup.
        if ($changed) { Invoke-Retry { [IO.File]::Copy($backup, $target, $true) } }
        $env:FLEETOP_RESTART_DIR = $null
        $gate.Dispose()
        $null = [Diagnostics.Process]::Start($target)
        $failed = $true
    }
} finally {
    $gate.Dispose()
}
# Delete only our files. Keep ready until the backup is gone for legacy clients.
foreach ($path in @($next, $backup, $ready, [IO.Path]::Combine($work, 'waiting'), $work)) {
    for ($i = 0; ; $i++) {
        try {
            if ($path -eq $work) { [IO.Directory]::Delete($path) }
            else { [IO.File]::Delete($path) }
            break
        } catch [IO.IOException], [UnauthorizedAccessException] {
            if ($i -ge 60) { throw }
            Start-Sleep -Milliseconds 500
        }
    }
}
if ($failed) { exit 1 }
