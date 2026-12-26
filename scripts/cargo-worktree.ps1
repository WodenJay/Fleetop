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
$devCommand = $arguments[0] -in 'build', 'b', 'check', 'c', 'clippy', 'run', 'r', 'test', 't', 'ui-smoke'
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

function Get-LockedOutput($line) {
    # LINK's localized quotes can be garbled. Cargo quotes both rename paths with backticks.
    if ($line -match '\bLNK1104:.*?([a-z]:[\\/].+\.\w+)') {
        if (Test-SharedTargetLock $Matches[1]) { return $Matches[1] }
    } elseif ($line -match 'failed to (remove file|rename) ') {
        foreach ($path in [regex]::Matches($line, '`([a-zA-Z]:[\\/][^`]+)`')) {
            if (Test-SharedTargetLock $path.Groups[1].Value) { return $path.Groups[1].Value }
        }
    }
}

function Get-IsolatedBuildDir {
    # GPUI repeats this path hundreds of times in sccache's Windows command line.
    $bytes = [Text.Encoding]::UTF8.GetBytes($repo.ToUpperInvariant())
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
    $path = Join-Path $main "target\$($hash.Substring(0, 8))"

    # Never let a short ID collision redirect cargo clean into another build.
    $owner = Join-Path $path ".fleetop-$hash"
    if (![IO.Directory]::Exists($path)) {
        $null = New-Item -ItemType Directory -Path $path
        [IO.File]::WriteAllText($owner, '')
    } elseif (![IO.File]::Exists($owner)) {
        throw "Isolated build directory already in use: $path"
    }
    $path
}

$oldTarget = $env:CARGO_TARGET_DIR
$oldBuild = $env:CARGO_BUILD_BUILD_DIR
$oldWrapper = $env:RUSTC_WRAPPER
$oldWorktree = $env:FLEETOP_WORKTREE
$oldIncremental = $env:CARGO_INCREMENTAL
$oldAllowIncremental = $env:SCCACHE_ALLOW_INCREMENTAL
Push-Location $repo
try {
    if ($arguments[0] -eq 'fmt') {
        & $program @arguments
        exit $LASTEXITCODE
    }
    $localTarget = Join-Path $repo 'target'
    $env:CARGO_TARGET_DIR = $isolated ? $localTarget : (Join-Path $main 'target')
    $env:FLEETOP_WORKTREE = $repo

    # An explicit Cargo target takes precedence over the environment, even on retry.
    $explicitTarget = $null
    $buildProfile = $env:CARGO_BUILD_PROFILE
    for ($i = 0; $i -lt $arguments.Count -and $arguments[$i] -ne '--'; $i++) {
        if ($arguments[$i] -eq '--target-dir') { $explicitTarget = $arguments[++$i] }
        elseif ($arguments[$i] -match '^--target-dir=(.+)$') { $explicitTarget = $Matches[1] }
        elseif ($arguments[$i] -cmatch '^(-[qv]*r|--release$)') { $buildProfile = 'release' }
        elseif ($arguments[$i] -eq '--profile') { $buildProfile = $arguments[++$i] }
        elseif ($arguments[$i] -match '^--profile=(.+)$') { $buildProfile = $Matches[1] }
    }
    $devBuild = $devCommand -and (!$buildProfile -or $buildProfile -in 'dev', 'test')
    $shared = !$explicitTarget -and $env:CARGO_TARGET_DIR -ne $localTarget
    $retry = $false
    $locked = $null
    for ($attempt = 0; $attempt -lt 2; $attempt++) {
        # Cargo drops its own lock before tests exit. UI smoke locks only through the fixture copy.
        $mutex = $null
        if ($program -eq 'cargo.exe') {
            $mutex = & "$PSScriptRoot\enter-worktree-lock.ps1" -Target ($explicitTarget ?? $env:CARGO_TARGET_DIR)
        }
        try {
            # Only repeated builds benefit from incremental state. sccache still caches dependencies.
            if ($devBuild -and !$env:CI) {
                $env:CARGO_INCREMENTAL = ($isolated -or $locked) ? '0' : ($oldIncremental ?? '1')
                if ($env:CARGO_INCREMENTAL -eq '1') {
                    $env:SCCACHE_ALLOW_INCREMENTAL = $oldAllowIncremental ?? '1'
                }
            }
            if (!$explicitTarget -and $repo -ne $main -and $env:CARGO_TARGET_DIR -eq $localTarget) {
                $env:CARGO_BUILD_BUILD_DIR = Get-IsolatedBuildDir
            }
            if ($attempt) {
                & $program @arguments
                exit $LASTEXITCODE
            }
            & $program @arguments 2>&1 | ForEach-Object {
                if ($shared -and !$locked) { $locked = Get-LockedOutput "$_" }
                if ($_ -is [System.Management.Automation.ErrorRecord]) {
                    if ("$_" -match 'sccache:.*os error 206') { $retry = $true }
                    [Console]::Error.WriteLine("$_")
                } else {
                    $_
                }
            }
        } finally {
            if ($mutex) { $mutex.ReleaseMutex(); $mutex.Dispose() }
        }
        if (!$LASTEXITCODE -or !($locked -or $retry)) { exit $LASTEXITCODE }
        if ($locked) {
            Write-Warning "Shared build output is locked: $locked. Retrying with -Isolated."
            $env:CARGO_TARGET_DIR = $localTarget
        }
        if ($retry) {
            Write-Warning 'sccache hit the Windows command length limit. Retrying without it.'
            $env:RUSTC_WRAPPER = ''
        }
    }
} finally {
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:CARGO_BUILD_BUILD_DIR = $oldBuild
    $env:RUSTC_WRAPPER = $oldWrapper
    $env:FLEETOP_WORKTREE = $oldWorktree
    $env:CARGO_INCREMENTAL = $oldIncremental
    $env:SCCACHE_ALLOW_INCREMENTAL = $oldAllowIncremental
    Pop-Location
}
