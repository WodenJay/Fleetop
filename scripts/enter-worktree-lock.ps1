# Return an owned mutex. Callers release it in finally on the acquiring thread.
param([string]$Target, [switch]$Desktop)

$ErrorActionPreference = 'Stop'
if ($Desktop) {
    $resource = 'UI smoke desktop'
    $key = 'desktop'
} else {
    $resource = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Target).TrimEnd('\')
    $key = $resource.ToUpperInvariant().Replace('\', '/')
}

$mutex = [Threading.Mutex]::new($false, "Local\Fleetop-$key")
$timer = [Diagnostics.Stopwatch]::StartNew()
$waiting = $false
try {
    if (!$mutex.WaitOne(5000)) {
        $waiting = $true
        [Console]::Error.WriteLine("[worktree] Waiting for $resource (5s)")
        $null = $mutex.WaitOne()
    }
} catch [Threading.AbandonedMutexException] {
    # Windows transferred ownership when the previous process exited.
}
if ($waiting) {
    $seconds = [math]::Round($timer.Elapsed.TotalSeconds, 1)
    [Console]::Error.WriteLine("[worktree] Acquired $resource after ${seconds}s")
}
$mutex
