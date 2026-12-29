# Run in a Windows desktop session: powershell.exe -NoProfile -File scripts/ui-smoke.ps1 [-Mode cards]
# -Scenario <name> runs ui-smoke/scenarios/<name>.ps1 instead of the screenshot matrix.
# -Scenario all runs every interaction in the selected mode, each with a fresh fixture.
param(
    [ValidateSet('overview','cards')][string]$Mode = 'overview',
    [ValidateSet('all','stop','tray','background','autostart','toggle','coldpeek','peek','stale','drag','search','update','incompatible','notes','draft','select','alerts','accelerators','users','filters','about','cpu','monitoring')][string]$Scenario,
    [switch]$OwnFixture
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot

if ($Scenario -eq 'all') {
    $cases = $MyInvocation.MyCommand.Parameters['Scenario'].Attributes.ValidValues
    foreach ($case in $cases) {
        if ($case -ne 'all') { & $PSCommandPath -Mode $Mode -Scenario $case }
    }
    return
}

# A killed script cannot run finally. A separate owner sees EOF on its input
# pipe and cleans only the private sandbox it created.
if ($OwnFixture) {
    $name = "$Mode-$([Guid]::NewGuid().ToString('N'))"
    $root = "$repo\target\ui-smoke\$name"
    New-Item -ItemType Directory -Path $root | Out-Null
    [Console]::WriteLine($name)
    $keep = [Console]::ReadLine() -eq 'screenshots'
    # Retain only requested screenshots. Never stop by process name alone.
    for ($attempt = 0; ; $attempt++) {
        foreach ($child in Get-Process fleetop,fleetop-gui,ssh -ErrorAction SilentlyContinue) {
            try {
                if ($child.Path -in "$root\fleetop.exe","$root\fleetop-gui.exe","$root\ssh.exe") {
                    $child.Kill()
                    $null = $child.WaitForExit(5000)
                }
            } catch [InvalidOperationException] { } finally { $child.Dispose() }
        }
        try {
            if ($keep) {
                Get-ChildItem -LiteralPath $root -Force | Where-Object Name -ne screenshots | Remove-Item -Recurse -Force
            } else {
                Remove-Item -LiteralPath $root -Recurse -Force
            }
            return
        } catch {
            if ($attempt -ge 20) { throw }
            Start-Sleep -Milliseconds 100
        }
    }
}

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
$usesCli = $Scenario -in 'monitoring','incompatible','stop','tray','select','notes','users','alerts','filters','accelerators'
$desktop = $null

$info = [Diagnostics.ProcessStartInfo]::new('powershell.exe', "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Mode $Mode -OwnFixture")
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$owner = [Diagnostics.Process]::Start($info)
try {
$name = $owner.StandardOutput.ReadLine()
if ($name -notmatch "^$Mode-[a-f0-9]{32}$") { throw 'Cannot start smoke fixture' }
$root = "$repo\target\ui-smoke\$name"
$build = & "$PSScriptRoot\enter-worktree-lock.ps1" -Target $target
try {
    & cargo build --locked --manifest-path "$repo\Cargo.toml" --target-dir $target --bin fleetop-gui
    if ($LASTEXITCODE) { throw 'Fleetop build failed' }
    if ($usesCli) {
        & cargo build --locked --manifest-path "$repo\Cargo.toml" --target-dir $target --bin fleetop
        if ($LASTEXITCODE) { throw 'Fleetop CLI build failed' }
    }
    # The private copies can run while the next worktree rebuilds the originals.
    Copy-Item "$target\debug\fleetop-gui.exe" $root
    if ($usesCli) { Copy-Item "$target\debug\fleetop.exe" $root }
} finally {
    $build.ReleaseMutex()
    $build.Dispose()
}
$desktop = & "$PSScriptRoot\enter-worktree-lock.ps1" -Desktop
Write-Output $root
. "$PSScriptRoot\ui-smoke\fixture.ps1"
. "$PSScriptRoot\ui-smoke\windows.ps1"
. "$PSScriptRoot\ui-smoke\actions.ps1"

function Test-Interaction($process) {
    $window = $process.MainWindowHandle
    $dpi = [Shot]::GetDpiForWindow($window) / 96.0
    $shots = "$root\screenshots"
    Save-Window $process 1100 "$shots\before.png"
    $before = Get-Bounds $window
    if ($Scenario -in 'search','update') {
        Open-Search
        Capture expanded
        foreach ($ch in 'lab-02'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
        Capture filtered
    }
    . "$PSScriptRoot\ui-smoke\scenarios\$Scenario.ps1"
    Write-Output "PASS: $Mode $Scenario"
}

$start = [Diagnostics.ProcessStartInfo]::new("$root\fleetop-gui.exe", '--ui-smoke')
$usesTray = $Scenario -in 'stop','tray','background','autostart','toggle','coldpeek','peek','accelerators'
if ($usesTray) { $start.Arguments += ' --tray' }
if ($Scenario -in 'autostart','toggle','coldpeek') { $start.Arguments = '--autostart' }
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.WorkingDirectory = $root
Set-FixtureEnvironment $start
if ($Scenario -eq 'incompatible') { $start.EnvironmentVariables['FLEETOP_TEST_OLD_CLIENT'] = '1' }
if ($usesCli) {
    $cli = [Diagnostics.ProcessStartInfo]::new("$root\fleetop.exe", 'status lab-01 --json')
    if ($Scenario -eq 'users') { $cli.Arguments = 'status --by-user --json' }
    $cli.UseShellExecute = $false
    $cli.CreateNoWindow = $true
    $cli.RedirectStandardOutput = $true
    Set-FixtureEnvironment $cli
}
if ($Scenario -eq 'background') {
    # An update must initialize the desktop without showing it or starting monitoring.
    $start.Arguments = '--version --check-startup'
    $start.RedirectStandardOutput = $true
    $probe = [Diagnostics.Process]::Start($start)
    try {
        $output = $probe.StandardOutput.ReadToEndAsync()
        for ($i = 0; !$probe.WaitForExit(25); $i++) {
            if ($i -ge 1200) { throw 'Desktop startup check timed out' }
            if ([Shot]::OtherVisibleWindow($probe.Id, [IntPtr]::Zero) -ne [IntPtr]::Zero) { throw 'Desktop check showed a window' }
        }
        if ($probe.ExitCode -or $output.Result.Trim() -notmatch '^fleetop-gui \S+ ready$' -or (Test-Path "$root\lab-01.sessions")) { throw 'Desktop startup check failed' }
    } finally {
        if (!$probe.HasExited) { $probe.Kill(); $probe.WaitForExit() }
        $probe.Dispose()
    }
    $start.RedirectStandardOutput = $false
    $start.Arguments = '--ui-smoke --tray'
    $start.EnvironmentVariables['FLEETOP_RESUME'] = '{"background":true}'
}
$notes = @{}
if (!$Scenario -or $Scenario -in 'notes','coldpeek','stop') {
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $notes['lab-01'] = @{ text = "Reserved for evaluation`nCheck results before restarting."; updated = $now - 11520 }
    $notes['lab-03'] = @{ text = 'Training overnight'; updated = $now - 600 }
}
foreach ($theme in 'fleetop-dark','fleetop-light','nord','catppuccin-latte') {
    foreach ($scale in 'normal','large') {
        $layout = @{
            mode = $Mode.ToLowerInvariant(); theme = $theme; scale = $scale
            shortcut_mode = $(if ($Scenario -in 'tray','coldpeek','peek','accelerators') { 'hold' } else { 'toggle' })
            groups = @(@{name='Training'; aliases=$aliases[0..7]}, @{name='Research'; aliases=$aliases[8..11]})
            hidden = @('lab-08'); names = @{'lab-03'='long-training-node-03'}
            notes = $notes; collapsed = @(if ($Scenario -eq 'draft') { 'Training','Research' })
        }
        if ($Scenario -eq 'coldpeek') { $layout.window_sizes = @{$Mode = @{width=1100;height=800}} }
        $layout | ConvertTo-Json -Depth 5 | Set-Content "$root\Fleetop\layout.json" -Encoding ASCII
        $p = [Diagnostics.Process]::Start($start)
        try {
            if ($Scenario -eq 'select') {
                $query = [Diagnostics.Process]::Start($cli)
                $status = $query.StandardOutput.ReadToEnd() | ConvertFrom-Json
                if (!$query.WaitForExit(5000) -or $query.ExitCode -or $status.data.servers[0].devices.Count -ne 8) { throw 'Shared status missing' }
                $query.Dispose()
            }
            if ($Scenario -in 'background','autostart','toggle','coldpeek') {
                Start-Sleep -Seconds 4
                if ($Scenario -eq 'autostart') {
                    if (!([Diagnostics.Process]::Start($start)).WaitForExit(5000)) { throw 'Duplicate autostart did not exit' }
                    Start-Sleep -Milliseconds 500
                }
                if ($p.HasExited) { throw 'Fleetop exited in the background' }
                if (Test-Path "$root\activations.txt") { throw 'Background start requested focus' }
                if ([Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero) -ne [IntPtr]::Zero) { throw 'Window visible after a background start' }
                if ($Scenario -in 'autostart','toggle','coldpeek') {
                    if ((Test-Path "$root\gui.pid") -or !(Test-Path "$root\lab-01.sessions")) { throw 'Expected monitoring without GUI' }
                    if ($Scenario -eq 'coldpeek') { Show-FromTray '--tap' }
                    elseif ($Scenario -eq 'toggle') { Show-FromTray '--press' } else { Show-FromTray }
                    for ($i=0; $i -lt 50 -and !(Test-Path "$root\gui.pid"); $i++) { Start-Sleep -Milliseconds 100 }
                    $p.Dispose()
                    $p = Get-FixtureGui
                    if ($Scenario -eq 'coldpeek') {
                        . "$PSScriptRoot\ui-smoke\cold-start.ps1"
                    }
                } else {
                    Show-FromTray
                }
            }
            for ($i = 0; $i -lt 75; $i++) {
                $p.Refresh()
                if ($p.HasExited) { throw 'Fleetop exited before opening a window' }
                if ($p.MainWindowTitle -eq 'Fleetop') { break }
                Start-Sleep -Milliseconds 200
            }
            if ($p.MainWindowTitle -ne 'Fleetop') { throw 'No Fleetop window' }
            if ($Scenario) { Test-Interaction $p; return }
            Save-Window $p 1100 "$root\screenshots\$theme-$scale-wide.png"
            Save-Window $p 440 "$root\screenshots\$theme-$scale-narrow.png"
        } catch {
            try { Save-ClickFailure } catch { Write-Warning "Click diagnostics failed: $_" }
            throw
        } finally {
            if (!$p.HasExited -and ($usesTray -or !$p.CloseMainWindow() -or !$p.WaitForExit(5000))) { $p.Kill() }
            $p.Dispose()
            $argsBeforeStop = $start.Arguments
            $start.Arguments = '--ui-smoke --stop'
            $stop = [Diagnostics.Process]::Start($start)
            if (!$stop.WaitForExit(5000) -or $stop.ExitCode) { throw 'Cannot stop fixture daemon' }
            $stop.Dispose()
            $start.Arguments = $argsBeforeStop
            if ($Scenario -eq 'select' -and @(Get-Content "$root\lab-01.sessions").Count -ne 2) { throw 'Expected one monitoring session per run' }
        }
    }
}
} finally {
    if ($desktop) { $desktop.ReleaseMutex(); $desktop.Dispose() }
    try {
        if ($desktop -and !$owner.HasExited) { $owner.StandardInput.WriteLine('screenshots') }
        $owner.StandardInput.Close()
        $owner.WaitForExit()
        if ($owner.ExitCode) { throw 'Smoke cleanup failed' }
    } finally { $owner.Dispose() }
}
