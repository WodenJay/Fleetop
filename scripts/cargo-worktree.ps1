#Requires -Version 7.5
# pwsh -File scripts/cargo-worktree.ps1 [-Isolated] <cargo arguments | ui-smoke [options]>

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
$common = git -C $repo rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE) { throw 'Cannot locate the main checkout' }
$main = Split-Path $common

# PowerShell's parameter binder can consume Cargo's -- separator as a switch.
$isolated = $args[0] -eq '-Isolated'
$arguments = $args
if ($isolated) { $arguments = @($args | Select-Object -Skip 1) }
$program = 'cargo.exe'
if ($arguments[0] -eq 'ui-smoke') {
    $program = 'powershell.exe'
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$PSScriptRoot\ui-smoke.ps1") + @($arguments | Select-Object -Skip 1)
}

function Test-SharedTargetLock($path) {
    $path = [IO.Path]::GetFullPath($path)
    if (!$path.StartsWith("$env:CARGO_TARGET_DIR\", [StringComparison]::OrdinalIgnoreCase)) { return $false }

    # Probe without creating or truncating the file. Only sharing/lock violations qualify.
    try {
        [IO.File]::Open($path, 'Open', 'Write', 'ReadWrite, Delete').Dispose()
        return $false
    } catch {
        return ($_.Exception.GetBaseException().HResult -band 0xffff) -in 32, 33
    }
}

# Cargo releases its build lock before tests and UI processes exit.
$mutex = [Threading.Mutex]::new($false, "Local\Fleetop-$($common.Replace('\', '/'))")
$oldTarget = $env:CARGO_TARGET_DIR
$oldWrapper = $env:RUSTC_WRAPPER
$oldWorktree = $env:FLEETOP_WORKTREE
Push-Location $repo
try {
    try { $null = $mutex.WaitOne() } catch [Threading.AbandonedMutexException] { }
    $localTarget = Join-Path $repo 'target'
    $env:CARGO_TARGET_DIR = $isolated ? $localTarget : (Join-Path $main 'target')
    $env:FLEETOP_WORKTREE = $repo

    $retry = $false
    $locked = $null
    & $program @arguments 2>&1 | ForEach-Object {
        # Match the absolute path even when LINK's localized quotes are garbled.
        if ($env:CARGO_TARGET_DIR -ne $localTarget -and "$_" -match '\bLNK1104:.*?([a-z]:[\\/].+\.\w+)') {
            if (Test-SharedTargetLock $Matches[1]) { $locked = $Matches[1] }
        }
        if ($_ -is [System.Management.Automation.ErrorRecord]) {
            if ("$_" -match 'sccache:.*os error 206') { $retry = $true }
            [Console]::Error.WriteLine("$_")
        } else {
            $_
        }
    }
    if ($LASTEXITCODE -and ($locked -or $retry)) {
        if ($locked) {
            Write-Warning "Shared build output is locked: $locked. Retrying with -Isolated."
            $env:CARGO_TARGET_DIR = $localTarget
        }
        if ($retry) {
            Write-Warning 'sccache hit the Windows command length limit. Retrying without it.'
            $env:RUSTC_WRAPPER = ''
        }
        & $program @arguments
    }
    exit $LASTEXITCODE
} finally {
    $mutex.ReleaseMutex()
    $mutex.Dispose()
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:RUSTC_WRAPPER = $oldWrapper
    $env:FLEETOP_WORKTREE = $oldWorktree
    Pop-Location
}
