# Run in a Windows desktop session: powershell.exe -NoProfile -File scripts/ui-smoke.ps1 [-Mode cards]
# -Scenario stop|tray|background|autostart|toggle|coldpeek|peek|stale|drag|search|update|incompatible|notes|draft|select|alerts|accelerators|users|filters|about|cpu|monitoring runs one interaction at normal scale instead of the screenshot matrix.
param(
    [ValidateSet('overview','cards')][string]$Mode = 'overview',
    [ValidateSet('stop','tray','background','autostart','toggle','coldpeek','peek','stale','drag','search','update','incompatible','notes','draft','select','alerts','accelerators','users','filters','about','cpu','monitoring')][string]$Scenario,
    [switch]$OwnFixture
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot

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
New-Item -ItemType Directory -Path "$root\.ssh", "$root\Fleetop", "$root\screenshots" | Out-Null
if ($Scenario -eq 'monitoring') {
    [IO.File]::WriteAllBytes("$root\Fleetop\usage.bytes", [BitConverter]::GetBytes([long]128000000))
    '@fleetop:truncated 10000 30000' | Set-Content "$root\lab-01.history" -Encoding ASCII -NoNewline
}
function Get-FixtureGui {
    $gui = [Diagnostics.Process]::GetProcessById([int](Get-Content "$root\gui.pid"))
    if ($gui.MainModule.FileName -ne "$root\fleetop-gui.exe") { throw 'Stale fixture PID' }
    return $gui
}
function Set-FixtureEnvironment($info) {
    foreach ($name in @($info.EnvironmentVariables.Keys)) {
        if ($name -like 'FLEETOP_*') { $info.EnvironmentVariables.Remove($name) }
    }
    $info.EnvironmentVariables['FLEETOP_HOME'] = $root
    $info.EnvironmentVariables['FLEETOP_UI_SMOKE'] = '1'
}
& rustc "$repo\crates\fleetop-cli\tests\support\ssh.rs" --out-dir $root
if ($LASTEXITCODE) { throw 'Cannot build isolated SSH fixture' }
$aliases = 1..12 | ForEach-Object { 'lab-{0:00}' -f $_ }
$aliases | ForEach-Object { "Host $_" } | Set-Content "$root\.ssh\config" -Encoding ASCII

# Feed real collector frames to the decoder: idle, busy, mixed, unknown, no GPUs and offline.
for ($n = 1; $n -le 11; $n++) {
    $count = switch ($n) { 3 {12} 4 {4} 10 {0} default {8} }
    $frame = @('@fleetop:gpu')
    $rows = @()
    for ($i = 0; $i -lt $count; $i++) {
        $k = ($i + $n) % 6
        $busy = $n -eq 2 -or ($n -ne 1 -and $k -ge 2)
        $util = if ($busy) { @(90,20,0,35,70,99)[$k] } else { 0 }
        $memory = if ($busy) { 4000 } else { 0 }
        $frame += "$i, NVIDIA H100, $util, $memory, 81920, Disabled"
        if ($n -eq 5 -and $i -lt 2) { continue }
        $rows += "gpu $i"
        if ($busy) {
            $user = @('lee','sam','amy')[$k % 3]
            $rows += "job $i $(100+$i) 4000", "ps $(100+$i) $user 1 10"
        }
    }
    $sample = $frame + '@fleetop:gpu-status 0' + '@fleetop:process' + $rows
    if ($Scenario -in 'cpu','monitoring') {
        $threads = @(64,128,32,96,192,8)[($n-1)%6]
        $sample = foreach ($t in 1..2) {
            $frame + '@fleetop:gpu-status 0' + '@fleetop:process' + $rows
            '@fleetop:system'
            'model AMD EPYC 7543'
            "cpu $(35*$t) 0 0 $(65*$t) 0 0 0 0"
            for ($i=0; $i -lt $threads; $i++) {
                $busy = ($i*17 + $n*3) % 101
                "cpu$i $($busy*$t) 0 0 $((100-$busy)*$t) 0 0 0 0"
            }
            'MemTotal: 134217728 kB'
            "MemAvailable: $($n*8000000) kB"
            'load 4.52'
            "clock 100 $(100+$t)"
            "task 321 lee 20 $(250*$t) 0 python"
            "task 322 amy 30 $(125*$t) 0 ffmpeg"
            "task 323 lee 90 $(100*$t) 0 worker"
            "task 324 sam 70 $(50*$t) 0 compiler"
            '@fleetop:end'
        }
    } else { $sample += '@fleetop:end' }
    $sample | Set-Content "$root\$($aliases[$n-1]).sample" -Encoding ASCII
}

if ($Scenario -eq 'accelerators') {
    @'
@fleetop:gpu
0,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source amd
0,MI300X,37,12288,196608
@fleetop:gpu-status 0
@fleetop:process
job 0 42 -
job 0 43 8192
ps 42 lee 50 120
ps 43 sam 10 240
args 42 121 2f7573722f62696e2f707974686f6e00747261696e2e707900
args 43 456 2f7573722f62696e2f586f7267003a3000
@fleetop:source ascend
0:0,910B,83,32768,65536
0:1,910B,0,-,65536
@fleetop:gpu-status 0
@fleetop:conditions
0:0,62,230,-,-,-,-
@fleetop:process
job 0:0 42 -
@fleetop:source tpu
/dev/accel0,TPU v4,-,-,-
/dev/accel1,TPU v4,0,-,32768
@fleetop:gpu-status 0
@fleetop:process
gpu /dev/accel0
@fleetop:end
'@ | Set-Content "$root\lab-01.sample" -Encoding ASCII
    @'
@fleetop:gpu
@fleetop:gpu-status 1
@fleetop:source amd
0,MI250X,0,0,65536
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:end
'@ | Set-Content "$root\lab-02.sample" -Encoding ASCII
}

if ($Scenario -eq 'filters') {
    'Host lab-01 lab-02' | Set-Content "$root\.ssh\config" -Encoding ASCII
    @'
@fleetop:gpu
0,A100,0,0,81920
1,H100,0,0,81920
2,A100,0,0,81920
3,H100,90,500,81920
4,A100,0,0,81920
5,H100,0,0,81920
6,A100,0,0,81920
7,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
gpu 2
job 3 1 300
job 3 2 200
ps 1 lee 1 30
ps 2 sam 2 10
gpu 4
gpu 5
gpu 6
gpu 7
@fleetop:end
'@ | Set-Content "$root\lab-01.sample" -Encoding ASCII
}

if ($Scenario -eq 'users') {
    'Host lab-01 lab-02' | Set-Content "$root\.ssh\config" -Encoding ASCII
    @'
@fleetop:gpu
0,T4,90,500,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 300
job 0 2 100
job 0 3 -
ps 1 lee 1 30
ps 2 lee 1 20
ps 3 sam 2 10
args 1 121 2f7573722f62696e2f707974686f6e00747261696e2e707900
@fleetop:system
users lee sam jo
@fleetop:end
'@ | Set-Content "$root\lab-01.sample" -Encoding ASCII
    '1024' | Set-Content "$root\lab-02.sample" -Encoding ASCII -NoNewline
}

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class Shot {
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int height,bool repaint);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, [Out] int[] rect);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,int w,int l);
    [DllImport("user32.dll")] public static extern bool RedrawWindow(IntPtr h,IntPtr rect,IntPtr region,uint flags);
    [DllImport("user32.dll")] static extern IntPtr FindWindowEx(IntPtr parent,IntPtr after,string cls,string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out int pid);
    public static IntPtr OtherVisibleWindow(int pid, IntPtr excluded) {
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowEx(IntPtr.Zero,h,null,null)) != IntPtr.Zero) {
            int owner;
            GetWindowThreadProcessId(h,out owner);
            if (owner == pid && h != excluded && IsWindowVisible(h)) return h;
        }
        return IntPtr.Zero;
    }
}
'@
[void][Shot]::SetThreadDpiAwarenessContext([IntPtr](-4))
# Fleetop opens off every display, where Windows sends no WM_PAINT, so GPUI's frames stall.
# Paint at about 60 Hz while waiting: RDW_INVALIDATE | RDW_INTERNALPAINT | RDW_UPDATENOW.
function Wait-Frames($handle, $ms) {
    $end = [DateTime]::Now.AddMilliseconds($ms)
    while ([DateTime]::Now -lt $end) {
        [void][Shot]::RedrawWindow($handle,0,0,0x103)
        Start-Sleep -Milliseconds 16
    }
}
function Save-Window($process, $width, $file) {
    $handle = $process.MainWindowHandle
    $dpi = [Shot]::GetDpiForWindow($handle) / 96.0
    $w = [int]($width * $dpi)
    $h = [int](800 * $dpi)
    $x,$y,$null,$null = Get-Bounds $handle
    if (![Shot]::MoveWindow($handle,$x,$y,$w,$h,$true)) { throw 'Resize failed' }
    Wait-Frames $handle 1500
    Save-Frame $handle $file
}
function Get-Bounds($handle) {
    $r = [int[]]::new(4)
    if (![Shot]::GetWindowRect($handle,$r)) { throw 'Cannot read window bounds' }
    $r[0],$r[1],($r[2]-$r[0]),($r[3]-$r[1])
}
function Save-Frame($handle, $file) {
    $x,$y,$w,$h = Get-Bounds $handle
    $bitmap = [Drawing.Bitmap]::new($w,$h)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $dc = $graphics.GetHdc()
        try {
            if (![Shot]::PrintWindow($handle,$dc,2)) { throw 'Capture failed' }
        } finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
        $bitmap.Save($file,[Drawing.Imaging.ImageFormat]::Png)
    } finally { $bitmap.Dispose() }
}

function Send-Input($handle, $msg, $w, $l) {
    if (![Shot]::PostMessage($handle,$msg,$w,$l)) { throw "Cannot post message $msg" }
}
function Move-Pointer($x, $y, $held = 0) {
    $point = ([int]($y*$dpi) -shl 16) + [int]($x*$dpi)
    Send-Input $window 0x200 $held $point
    Wait-Frames $window 120
    $point
}
function Click($x,$y) {
    $point = Move-Pointer $x $y
    Send-Input $window 0x201 1 $point
    Send-Input $window 0x202 0 $point
}
function Capture($name) {
    Wait-Frames $window 650
    Save-Frame $window "$shots\$name.png"
}
# Count visibly changed samples in a logical-pixel region, ignoring subtle shading.
function Changes($from,$to,$x,$y,$width,$height) {
    $a = [Drawing.Bitmap]::new("$shots\$from.png")
    $b = [Drawing.Bitmap]::new("$shots\$to.png")
    $count = 0
    try {
        for ($i = $x; $i -lt $x+$width; $i+=2) {
            for ($j = $y; $j -lt $y+$height; $j+=2) {
                $u = [int]($i*$dpi); $v = [int]($j*$dpi)
                if ([Math]::Abs([int]$a.GetPixel($u,$v).B - $b.GetPixel($u,$v).B) -gt 40) { $count++ }
            }
        }
    } finally { $a.Dispose(); $b.Dispose() }
    $count
}
# Drag lab-01 past lab-02 and return the saved Training order.
function Drag-FirstCard {
    # GPUI cancels inactive drags. Send WM_ACTIVATE to the fixture only.
    Send-Input $window 0x006 1 0
    # Overview flows horizontally; Cards stacks vertically.
    $point = Move-Pointer 90 190
    Send-Input $window 0x201 1 $point
    $null = Move-Pointer 115 195 1
    if ($Mode -eq 'overview') { $point = Move-Pointer 395 200 1 }
    else { $point = Move-Pointer 110 425 1 }
    Capture preview
    Send-Input $window 0x202 0 $point
    Capture dropped
    $layout = Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json
    $layout.groups[0].aliases -join ','
}
# The offscreen fixture records requests instead of taking desktop focus.
function Assert-OneActivationRequest($handle, $step) {
    $log = "$root\activations.txt"
    $requests = @(Get-Content $log -ErrorAction Ignore)
    if ($requests.Count -ne 1 -or $requests[0] -ne $handle.ToString()) {
        throw "Expected one activation request for $handle after $step; got [$requests]"
    }
    Remove-Item $log
}
function Show-FromTray($action = '--show') {
    $start.Arguments = "--ui-smoke $action"
    $request = [Diagnostics.Process]::Start($start)
    if (!$request.WaitForExit(5000) -or $request.ExitCode) { throw 'Tray show failed' }
    $request.Dispose()
    $start.Arguments = '--ui-smoke --tray'
}
function Start-ColdPeek {
    Remove-Item "$root\gui.pid","$root\peek.shown" -ErrorAction Ignore
    Show-FromTray '--press'
    for ($i=0; $i -lt 100 -and !(Test-Path "$root\peek.shown"); $i++) { Start-Sleep -Milliseconds 50 }
    Get-FixtureGui
}
# In the content of a peek as wide as the 1100dp main window. The stage starts 88dp before
# the parked main window, on a fixture screen that is 1920 pixels wide.
function Get-PeekLeft { 88 + (1920/$dpi - 1100)/2 }
function Move-InPeek($x, $y) {
    Move-Pointer ((Get-PeekLeft) + $x) (100 + $y)
}
function Click-InPeek($x, $y) {
    $point = Move-InPeek $x $y
    Send-Input $window 0x201 1 $point
    Send-Input $window 0x202 0 $point
}
function Edit-PeekNote([char]$letter) {
    if ($Mode -eq 'overview') { Click-InPeek 166 66 } else { Click-InPeek 1010 85 }
    Wait-Frames $window 450
    Send-Input $window 0x102 ([int]$letter) 1
    Wait-Frames $window 250
}
function Test-Interaction($process) {
    $window = $process.MainWindowHandle
    $dpi = [Shot]::GetDpiForWindow($window) / 96.0
    $shots = "$root\screenshots"
    Save-Window $process 1100 "$shots\before.png"
    $before = Get-Bounds $window
    if ($Scenario -in 'search','update') {
        Click 841 24
        Capture expanded
        foreach ($ch in 'lab-02'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
        Capture filtered
    }
    switch ($Scenario) {
        'monitoring' {
            Wait-Frames $window 1200
            Click 199 24
            Capture stats
            Click 1035 421
            Capture calendar
            if ((Changes stats calendar 225 175 810 480) -lt 500) { throw 'Daily trend did not open calendar' }
            Click 890 522
            Capture explorer
            if ((Changes calendar explorer 225 175 810 480) -lt 500) { throw 'Model did not open explorer' }
            Click 290 298
            Capture stats-devices
            Click 80 216
            Capture fleet
            Click 80 257
            Capture leaderboard
            Click 333 290
            Capture stats-person
            if ((Changes leaderboard stats-person 225 175 810 480) -lt 500) { throw 'Missing personal statistics' }
            Click 80 298
            Capture traffic
            Click 86 743
            Capture storage
            # The storage path can wrap to a second line in a worktree.
            foreach ($clearY in 254,267) {
                Click 430 $clearY
                Capture reset-confirmation
                if ((Changes storage reset-confirmation 320 80 460 160) -ge 300) { break }
                if ($clearY -eq 267) { throw 'Missing statistics reset confirmation' }
            }
            Click 640 198
            Wait-Frames $window 300
            function Read-Usage($truncated) {
                $cli.Arguments = 'stats monitoring --period all --json'
                $query = [Diagnostics.Process]::Start($cli)
                try {
                    $reply = $query.StandardOutput.ReadToEnd() | ConvertFrom-Json
                    if (!$query.WaitForExit(5000) -or $query.ExitCode) { throw 'Failed: stats monitoring' }
                    if ($reply.data.totals.history_truncated -ne $truncated) { throw 'Unexpected history truncation status' }
                    $reply.data.lifetime_bytes
                } finally { $query.Dispose() }
            }
            if ((Read-Usage $true) -lt 128000000) { throw 'Cancel cleared network usage' }
            Click 430 $clearY
            Wait-Frames $window 300
            Click 720 198
            Capture statistics-reset
            Click 32 110
            Click 968 24
            Capture general
            # Monitoring continues, so another sample may already be saved.
            if ((Read-Usage $false) -ge 128000000) { throw 'Network usage did not reset' }
            if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Usage reset restarted monitoring' }
            Click 1058 516
            Capture gpu-settings
            Click 1058 575
            Wait-Frames $window 300
            if ((Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).monitoring -ne 'gpu_only') { throw 'Last monitor was not locked' }
            Click 48 102
            Capture gpu-only
            Click 968 24
            Wait-Frames $window 400
            Click 1058 516
            Wait-Frames $window 400
            Click 1058 575
            Capture cpu-settings
            if ((Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).monitoring -ne 'cpu_only') { throw 'GPU did not switch off' }
            Click 48 102
            Capture cpu-only
            if ((Changes gpu-only cpu-only 35 175 950 350) -lt 500) { throw 'Resource view did not follow monitoring' }
        }
        'cpu' {
            Click 646 24
            Capture cpu
            Save-Window $process 460 "$shots\narrow.png"
            Save-Window $process 1100 "$shots\restored.png"
            Click 110 205
            Capture detail
            $other = if ($Mode -eq 'cards') { 775 } else { 700 }
            Click $other 24
            Capture layout
            if ((Changes detail layout 35 95 380 70) -gt 60) { throw 'Layout switch closed detail' }
            Click 597 24
            Capture gpu-detail
            if ((Changes before cpu 35 175 950 350) -lt 500) { throw 'CPU cards did not open' }
            if ((Changes detail gpu-detail 35 175 950 350) -lt 500) { throw 'Resource switch in detail failed' }
        }
        'about' {
            Click 968 24
            Capture general
            Click 80 296
            Capture about
            if ((Changes general about 270 160 800 420) -lt 300) { throw 'About did not open' }
            if ((Changes general about 20 320 210 135) -gt 20) { throw 'About expanded sidebar entries' }
        }
        'filters' {
            $top = if ($Mode -eq 'overview') { 105 } else { 111 }
            $corner = if ($Mode -eq 'overview') { 163 } else { 173 }
            Click 941 24
            Wait-Frames $window 400
            foreach ($ch in 'a100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Capture search
            $null = Move-Pointer 90 190
            Click 27 $corner
            Click 567 752
            Capture whole
            $clipboard = "$root\clipboard.txt"
            if ((Get-Content $clipboard -Raw) -ne 'Available GPU: lab-01: GPU0 1 2 4 5 6 7') { throw 'Search lost whole-card copy' }
            Click 160 $top
            Capture panel
            if ((Changes search panel 30 125 800 110) -lt 150) { throw 'Filters did not open' }
            Click 100 ($top+41)
            Wait-Frames $window 250
            foreach ($ch in 'h100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Click 420 ($top+41)
            Click 220 ($top+71)
            Click 615 ($top+41)
            Capture combined
            Click 160 $top
            Capture filtered
            Click 567 752
            Capture copied
            $cli.Arguments = 'free lab-01 --model H100 --vendor nvidia --share'
            $query = [Diagnostics.Process]::Start($cli)
            $share = $query.StandardOutput.ReadToEnd().Trim()
            if (!$query.WaitForExit(5000) -or $query.ExitCode -or $share -ne 'Available GPU: lab-01: GPU1 5 7' -or (Get-Content $clipboard -Raw) -ne $share) { throw "Filtered copy disagrees with CLI: $share" }
            $query.Dispose()
            Click 160 $top
            Click 615 ($top+41)
            Click 240 ($top+41)
            Wait-Frames $window 250
            foreach ($ch in 'sam'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Click 160 $top
            Capture shared
            Click 110 ($corner+27)
            Capture detail
            Send-Input $window 0x100 27 1
            Send-Input $window 0x101 27 1
            Capture returned
            if ((Changes whole filtered 300 53 500 23) -lt 30 -or (Changes filtered shared 110 ($top+20) 65 30) -lt 2) { throw 'Summaries did not follow device matches' }
            if ((Changes shared detail 30 125 800 300) -lt 300 -or (Changes shared returned 300 53 500 23) -gt 10) { throw 'Detail did not open and return to filtered results' }
            Click 440 $top
            Capture reset
            Click 567 752
            Capture restored
            if ((Changes whole reset 300 53 500 23) -gt 10 -or (Get-Content $clipboard -Raw) -ne 'Available GPU: lab-01: GPU0 1 2 4 5 6 7') { throw 'Reset did not restore whole-card results' }
        }
        'users' {
            Click 105 105
            Capture users
            if ((Changes before users 30 100 800 100) -lt 100) { throw 'Users view did not open' }
            Click 920 139
            Click 70 173
            Capture jobs
            if ((Changes users jobs 30 230 750 150) -lt 100) { throw 'Missing job details' }
            foreach ($servers in 2,1) {
                if ($servers -eq 1) {
                    'disconnect' | Set-Content "$root\lab-02.sample" -Encoding ASCII -NoNewline
                    Wait-Frames $window 1500
                    Capture changed
                }
                $query = [Diagnostics.Process]::Start($cli)
                $users = ($query.StandardOutput.ReadToEnd() | ConvertFrom-Json).data.users
                if (!$query.WaitForExit(5000) -or $users.lee.servers -ne $servers -or $users.lee.devices -ne $servers `
                    -or $users.lee.processes -ne ($servers+1) -or $users.lee.memory_mib -ne (300+100*$servers) `
                    -or !$users.lee.memory_complete -or $users.sam.processes -ne 1 -or $users.sam.memory_complete -or $users.jo) {
                    throw 'Unexpected CLI usage'
                }
                $query.Dispose()
            }
            if ((Changes jobs changed 30 125 1000 400) -lt 60) { throw 'Jobs did not refresh' }
            Click 941 24
            Wait-Frames $window 400
            foreach ($ch in 'SAM'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Capture filtered
            if ((Changes changed filtered 30 195 700 150) -lt 100) { throw 'Users not filtered' }
            Send-Input $window 0x100 27 1
            Send-Input $window 0x101 27 1
            Save-Window $process 440 "$shots\narrow.png"
            Save-Window $process 1100 "$shots\cleared.png"
            Click 54 105
            Capture restored
            if ((Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).users_view) { throw 'Did not return to Servers' }
        }
        'accelerators' {
            Click 78 199
            [void](Move-Pointer 500 400)
            Capture detail
            $point = ([int](($before[1]+400*$dpi)) -shl 16) + [int]($before[0]+500*$dpi)
            Send-Input $window 0x20a (-1200 -shl 16) $point
            Capture processes
            Click 500 637
            Capture expanded
            Click 990 697
            Capture filtered
            $cli.Arguments = 'ps lab-01 --all --wide --json'
            $query = [Diagnostics.Process]::Start($cli)
            try {
                $output = $query.StandardOutput.ReadToEndAsync()
                if (!$query.WaitForExit(5000)) { throw 'Process query timed out' }
                $jobs = ($output.Result | ConvertFrom-Json).data.jobs
                $shared = $jobs | Where-Object pid -eq 42
                $ignored = $jobs | Where-Object ignored
                if ($query.ExitCode -ne 3 -or $jobs.Count -ne 2 -or $shared.devices.Count -ne 2 -or
                    $ignored.pid -ne 43 -or $ignored.program -ne 'Xorg' -or $ignored.memory_mib -ne 8192 -or
                    $shared.command -or $ignored.command -or $output.Result -match 'train\.py|command_hash') {
                    throw 'CLI did not match the shared and ignored jobs shown in the GUI'
                }
            } finally {
                if (!$query.HasExited) { $query.Kill(); $query.WaitForExit() }
                $query.Dispose()
            }
            Click 560 590
            Capture show-ignored
            Click 390 590
            Capture ignored
            Click 1010 672
            Capture unignored
            $layout = Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json
            if ($layout.ignored.'lab-01') { throw 'Unignore did not remove the rule' }
            Send-Input $window 0x100 27 1
            Send-Input $window 0x101 27 1
            Save-Window $process 440 "$shots\narrow.png"
            Show-FromTray '--press'
            Start-Sleep -Milliseconds 600
            $peek = [Shot]::OtherVisibleWindow($process.Id, $window)
            if ($peek -eq [IntPtr]::Zero) { throw 'Peek window missing' }
            Wait-Frames $peek 650
            Save-Frame $peek "$shots\peek.png"
            Show-FromTray '--release'
            Wait-Frames $peek 650
            Show-FromTray
            Start-Sleep -Milliseconds 600
            $process.Refresh()
            $window = $process.MainWindowHandle
            Save-Window $process 1100 "$shots\restored.png"
            return
        }
        'background' {
            Capture opened
            Assert-OneActivationRequest $window 'opening from the background'
        }
        'autostart' {
            Assert-OneActivationRequest $window 'first tray click after login'
            Show-FromTray
            Wait-Frames $window 600
            Assert-OneActivationRequest $window 'second tray click after login'
            Click 968 24
            Capture general
            Click 1058 216
            Capture enabled
            if ((Get-Content "$root\login" -Encoding UTF8) -ne ('"' + $start.FileName + '" --autostart')) { throw 'Wrong login command' }
            Click 1058 216
            Capture disabled
            if (Test-Path "$root\login") { throw 'Cannot disable login independently' }
            if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Duplicate monitoring' }
            Click 1058 216
            Wait-Frames $window 450
            if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) { throw 'Login kept the GUI open' }
            if (!(Test-Path "$root\login")) { throw 'Closing the GUI disabled login' }
            return
        }
        'coldpeek' {
            Assert-OneActivationRequest $window 'Keep peek after idle expiry'
            Click 688 512
            Wait-Frames $window 500
            $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
            if ($saved.text -ne ($notes['lab-01'].text + 'XY')) { throw 'Failed to recover the draft' }
            if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) { throw 'Main window retained after close' }
            Write-Output "PASS: $Mode $Scenario"
            return
        }
        'toggle' {
            Assert-OneActivationRequest $window 'cold Toggle'
            Click 968 24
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
            Write-Output "PASS: $Mode $Scenario"
            return
        }
        'stop' {
            if ($Mode -eq 'overview') { $x = 166; $y = 180 } else { $x = 995; $y = 201 }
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
            return
        }
        'tray' {
            Assert-OneActivationRequest $window 'startup'
            Click 841 24
            Wait-Frames $window 450
            foreach ($ch in 'lab-01'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Capture filtered
            $cli.Arguments = 'status lab-01 --json --watch --count 5'
            $watch = [Diagnostics.Process]::Start($cli)
            try {
                $first = $watch.StandardOutput.ReadLineAsync()
                if (!$first.Wait(5000) -or ($first.Result | ConvertFrom-Json).data.servers[0].devices.Count -ne 8) { throw 'Watch did not start' }
                if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000) -or $process.ExitCode) { throw 'Closing did not exit the GUI cleanly' }
                Copy-Item "$root\lab-04.sample" "$root\lab-01.sample" -Force
                $tail = $watch.StandardOutput.ReadToEndAsync()
                if (!$watch.WaitForExit(8000) -or $watch.ExitCode) { throw 'Watch interrupted by close' }
                $last = ($tail.Result.Trim() -split "`n")[-1] | ConvertFrom-Json
                if ($last.data.servers[0].devices.Count -ne 4) { throw 'Watch missed the new sample' }
            } finally {
                if (!$watch.HasExited) { $watch.Kill() }
                $watch.Dispose()
            }
            Show-FromTray
            for ($i=0; $i -lt 50 -and (Get-Content "$root\gui.pid") -eq $process.Id; $i++) { Start-Sleep -Milliseconds 100 }
            $restored = Get-FixtureGui
            try {
                for ($i=0; $i -lt 50 -and $restored.MainWindowHandle -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $restored.Refresh() }
                $window = $restored.MainWindowHandle
                Capture restored
                Assert-OneActivationRequest $window 'tray launch'
                if ((Changes filtered restored 260 160 700 280) -lt 200) { throw 'Search survived a fresh session' }
                if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Collector restarted' }
                if (!([Diagnostics.Process]::Start($start)).WaitForExit(5000)) { throw 'Relaunch did not exit' }
                Wait-Frames $window 500
                Assert-OneActivationRequest $window 'relaunch'
                Show-FromTray '--press'
                Start-Sleep -Milliseconds 900
                $peek = [Shot]::OtherVisibleWindow($restored.Id, $window)
                if ($peek -eq [IntPtr]::Zero) { throw 'Missing Peek before tray Exit' }
                Save-Frame $peek "$shots\before-exit.png"
                Show-FromTray '--release'
                Wait-Frames $peek 650
                if ([Shot]::IsWindowVisible($peek) -or $restored.HasExited) { throw 'Expected warm Peek' }
                Show-FromTray '--stop'
                if (!$restored.WaitForExit(5000) -or $restored.ExitCode) { throw 'Tray Exit left the GUI running' }
            } finally {
                if (!$restored.HasExited -and (!$restored.CloseMainWindow() -or !$restored.WaitForExit(5000))) { $restored.Kill() }
                $restored.Dispose()
            }
            return
        }
        'peek' {
            Assert-OneActivationRequest $window 'startup'
            foreach ($state in 'inactive','active','interrupted','keep','settings','detail','tray') {
                $keeps = $state -in 'keep','settings','detail'
                if ($state -eq 'settings') {
                    Click 968 24
                    Capture settings
                }
                if ($state -eq 'keep') {
                    Click 27 $(if ($Mode -eq 'overview') { 163 } else { 173 })
                    $null = Move-Pointer 600 60
                    Capture picked
                }
                # Simulate activation only inside the fixture, never take desktop focus.
                if ($state -eq 'active') { Send-Input $window 0x006 1 0 }
                Show-FromTray '--press'
                Start-Sleep -Milliseconds 600
                $peek = [Shot]::OtherVisibleWindow($process.Id, $window)
                if ($peek -eq [IntPtr]::Zero) { throw "Peek window missing ($state)" }
                Wait-Frames $peek 650
                Save-Frame $peek "$shots\peek-$state.png"
                if ([Shot]::IsWindowVisible($window)) { throw 'Main window still visible during Peek' }
                if ($state -eq 'inactive' -and $Mode -eq 'cards') {
                    # The cards do not fit on the screen.
                    $main = $window
                    $window = $peek
                    $null = Move-InPeek 500 300
                    $at = Get-Bounds $peek
                    $x = [int]($at[0] + ((Get-PeekLeft) + 500)*$dpi)
                    Send-Input $peek 0x20a (-240 -shl 16) (([int]($at[1] + 400*$dpi) -shl 16) + $x)
                    Capture peek-scrolled
                    if ((Changes peek-inactive peek-scrolled 200 160 1000 300) -lt 300) { throw 'A tall Peek did not scroll' }
                    $window = $main
                }
                if ($state -eq 'keep' -and (Changes peek-active peek-keep 190 100 1000 300) -gt 50) { throw 'Peek did not hide the selection' }
                if ($state -eq 'settings' -and (Changes peek-active peek-settings 190 100 1000 300) -gt 50) { throw 'Peek did not hide Settings' }
                if ($state -eq 'detail') {
                    $window = $peek
                    Click-InPeek 90 60
                    Capture peek-opened
                    if ((Changes peek-detail peek-opened 700 240 500 150) -lt 300) { throw 'Peek did not open the detail' }
                }
                if ($state -eq 'inactive') {
                    Set-Content "$root\modifier-up" 1
                    Wait-Frames $peek 400
                    if (![Shot]::IsWindowVisible($peek)) { throw 'Releasing Alt closed Peek before F went up' }
                }
                if ($state -eq 'tray') { Show-FromTray } else { Show-FromTray '--release' }
                if ($state -eq 'inactive') { Remove-Item "$root\modifier-up" }
                if ($state -eq 'interrupted') {
                    Set-Content "$root\modifier-up" 1
                    Start-Sleep -Milliseconds 45
                    Remove-Item "$root\modifier-up"
                    Show-FromTray '--press'
                    Wait-Frames $peek 650
                    if (![Shot]::IsWindowVisible($peek)) { throw 'Modifier release did not interrupt Keep peek' }
                    Show-FromTray '--release'
                }
                if ($keeps) { Show-FromTray '--press' }
                # Keep peek flies back and waits for the main window before the stage goes.
                Wait-Frames $peek $(if ($keeps) { 1500 } else { 650 })
                if ([Shot]::IsWindowVisible($peek)) { throw 'Peek did not close' }
                if (!$keeps -and $state -ne 'tray') {
                    if ([Shot]::OtherVisibleWindow($process.Id, $peek) -ne [IntPtr]::Zero) { throw 'Main window returned after Peek' }
                    Show-FromTray
                }
                Start-Sleep -Milliseconds 600
                $process.Refresh()
                $window = $process.MainWindowHandle
                if ($window -eq [IntPtr]::Zero) { throw 'Main window did not reopen' }
                Capture "restored-$state"
                Assert-OneActivationRequest $window "restoring from Peek ($state)"
                if ($state -eq 'keep') {
                    if ((Changes picked restored-keep 380 730 340 40) -gt 50) { throw 'The selection did not return with the main window' }
                    Send-Input $window 0x100 27 1
                    Send-Input $window 0x101 27 1
                    Capture restored-keep
                    if ((Changes picked restored-keep 380 730 340 40) -lt 50) { throw 'Esc did not clear the selection' }
                }
                if ($state -eq 'settings') {
                    # The fixture resizes a new window, which narrows the sidebar.
                    if ((Changes settings restored-settings 890 190 190 420) -gt 50) { throw 'Settings did not return with the main window' }
                    Click 48 102
                    Wait-Frames $window 400
                }
                if ($state -eq 'detail') {
                    if ((Changes restored-keep restored-detail 30 90 1000 500) -lt 300) { throw 'Keep peek lost the open detail' }
                    Send-Input $window 0x100 27 1
                    Send-Input $window 0x101 27 1
                    Capture closed-detail
                    if ((Changes restored-keep closed-detail 30 90 1000 500) -gt 50) { throw 'Esc did not close the kept detail' }
                }
            }
            Show-FromTray
            Wait-Frames $window 600
            Assert-OneActivationRequest $window 'showing an open window'
        }
        'stale' {
            if ($Mode -ne 'overview') { throw 'Stale layout check requires overview mode' }
            $null = Move-Pointer 395 200
            Capture hovered
            Rename-Item "$root\lab-01.sample" lab-01.paused
            Wait-Frames $window 15500
            Capture stale
            Rename-Item "$root\lab-01.paused" lab-01.sample
            Capture recovered
            if ((Changes hovered stale 80 170 100 26) -lt 10 -or (Changes hovered recovered 80 170 100 26) -gt 10) {
                throw 'Expected lab-01 to go stale and recover'
            }
            foreach ($frame in 'hovered','stale','recovered') {
                if ((Changes before $frame 42 255 180 68) -gt 20) { throw "Second row moved: $frame" }
            }
        }
        'incompatible' {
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
            Write-Output "PASS: $Mode $Scenario"
            return
        }
        'update' {
            $point = Move-Pointer 90 190
            Send-Input $window 0x204 2 $point
            Send-Input $window 0x205 0 $point
            Wait-Frames $window 300
            Click 150 291
            Wait-Frames $window 400
            Click 550 259
            Wait-Frames $window 200
            foreach ($ch in 'H100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Capture draft
            Set-Content "$root\update.ready" 'verified' -Encoding ASCII
            if (!$process.WaitForExit(10000) -or $process.ExitCode) { throw 'Update did not close the desktop' }
            $session = Get-Content "$root\update-session.json" -Raw | ConvertFrom-Json
            if ($session.dialog.Alert[1][1] -ne 'H100') { throw 'Missing alert draft' }
            Remove-Item "$root\update.ready"
            $restored = [Diagnostics.Process]::Start($start)
            try {
                for ($i=0; $i -lt 75 -and $restored.MainWindowHandle -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $restored.Refresh() }
                $window = $restored.MainWindowHandle
                Wait-Frames $window 1500
                Capture resumed
                # Compare the title and typed value, not the focused field's border.
                if ((Changes filtered resumed 350 95 360 55) -lt 150 -or (Changes draft resumed 350 249 100 18) -gt 10) { throw 'Update lost the open dialog' }
                Send-Input $window 0x100 27 1
                Send-Input $window 0x101 27 1
                Capture restored
                if (((Get-Bounds $window)[2..3] -join ',') -ne ($before[2..3] -join ',')) { throw 'Update lost window size' }
                if (Test-Path "$root\update-session.json") { throw 'Session was not consumed' }
                if ((Changes before filtered 50 180 400 170) -lt 150 -or (Changes filtered restored 50 180 400 170) -gt 50) { throw 'Update lost search results' }
            } finally {
                if (!$restored.HasExited -and (!$restored.CloseMainWindow() -or !$restored.WaitForExit(5000))) { $restored.Kill() }
                $restored.Dispose()
            }
            Write-Output "PASS: $Mode $Scenario"
            return
        }
        'search' {
            Send-Input $window 0x100 27 1
            Send-Input $window 0x101 27 1
            Capture cleared
            if ((Changes before expanded 520 8 260 35) -lt 60 -or (Changes before cleared 520 8 260 35) -gt 30) { throw 'Search did not expand and collapse' }
            if ((Changes before filtered 50 180 400 170) -lt 150 -or (Changes before cleared 50 180 400 170) -gt 50) { throw 'Search did not filter and restore hosts' }
        }
        'alerts' {
            function Alert-Command($arguments) {
                $cli.Arguments = "alert $arguments --json"
                $query = [Diagnostics.Process]::Start($cli)
                $reply = $query.StandardOutput.ReadToEnd() | ConvertFrom-Json
                if (!$query.WaitForExit(5000) -or $query.ExitCode) { throw "Failed: alert $arguments" }
                $query.Dispose()
                $reply.data
            }
            # lab-02 stays busy, so the reminder must remain armed until canceled.
            if ($Mode -eq 'overview') { $x = 395; $y = 200 } else { $x = 110; $y = 425 }
            foreach ($state in 'armed','canceled') {
                $point = Move-Pointer $x $y
                Send-Input $window 0x204 2 $point
                Send-Input $window 0x205 0 $point
                Capture "menu-$state"
                Click ($x+60) ($y+73)
                Capture $state
                $alerts = (Alert-Command list).alerts
                if ($state -eq 'armed') {
                    if ($alerts[0].targets[0] -ne 'lab-02' -or $alerts[0].state -ne 'waiting') { throw 'Desktop alert missing' }
                    $null = Alert-Command "remove $($alerts[0].id)"
                    if ((Alert-Command list).alerts.Count) { throw 'CLI cancellation failed' }
                    $null = Alert-Command 'add lab-02'
                    Wait-Frames $window 400
                } elseif ($alerts.Count) { throw 'Desktop cancellation failed' }
            }
            $point = Move-Pointer $x $y
            Send-Input $window 0x204 2 $point
            Send-Input $window 0x205 0 $point
            Wait-Frames $window 300
            Click ($x+60) ($y+101)
            Capture conditions
            foreach ($field in @(@(197,'nvidia'),@(259,'H100'),@(321,'4'),@(383,'64GiB'))) {
                Click 550 $field[0]
                Wait-Frames $window 200
                foreach ($ch in $field[1].ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            }
            Capture filled
            Click 700 430
            Wait-Frames $window 400
            $custom = (Alert-Command list).alerts[0]
            $match = $custom.condition.matching
            if ($match.vendor -ne 'nvidia' -or $match.model -ne 'H100' -or $match.min_count -ne 4 -or $match.min_memory_mib -ne 65536) { throw 'Missing custom alert conditions' }
            $null = Alert-Command "remove $($custom.id)"
            Click 968 24
            Wait-Frames $window 400
            Click 80 258
            Capture empty
            $null = Alert-Command 'add lab-02'
            Capture waiting
            Click 1035 248
            Capture canceled-by-id
            if ((Alert-Command list).alerts.Count) { throw 'Desktop did not cancel waiting alert' }
            $added = Alert-Command 'add lab-01 --vendor nvidia --model H100 --min-count 4 --min-memory 64GiB'
            Wait-Frames $window 2500
            Capture triggered
            $completed = (Alert-Command list).alerts[0]
            if ($completed.id -ne $added.id -or $completed.triggered.alias -ne 'lab-01') { throw 'Missing completed alert' }
            if ((Changes empty triggered 270 200 800 320) -lt 100) { throw 'Alert list did not update' }
            Click 1035 248
            Capture deleted
            if ((Alert-Command list).alerts.Count) { throw 'Desktop did not delete completed alert' }
            Click 355 263
            Capture scopes
            Click 355 298
            Capture fleet-dialog
            Click 700 430
            Capture fleet-alert
            if ((Alert-Command list).alerts[0].targets -ne 'all_visible') { throw 'Desktop fleet alert missing' }
        }
        'notes' {
            if ($Mode -eq 'overview') { $x = 166; $y = 180 } else { $x = 995; $y = 201 }
            Click 841 24
            Capture expanded
            foreach ($ch in 'lab'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Capture filtered
            if ($Mode -eq 'overview') {
                $frame = [Drawing.Bitmap]::new("$shots\filtered.png")
                try {
                    $fill = $frame.GetPixel([int]($x*$dpi), [int]($y*$dpi))
                    if ($fill.R - $fill.B -lt 25) { throw 'Expected yellow note button before hover' }
                } finally { $frame.Dispose() }
            }
            $null = Move-Pointer $x $y
            Capture hover
            foreach ($key in 27,13,0) {
                Click $x $y
                Capture "edit-$key"
                Send-Input $window 0x102 ([int][char]'X') 1
                if ($key) {
                    Send-Input $window 0x100 $key 1
                    Send-Input $window 0x101 $key 1
                } else { Click 400 105 }
                Capture "closed-$key"
                $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
                $expected = $notes['lab-01'].text + @{27='';13='X';0='XX'}[$key]
                if ($saved.text -ne $expected) { throw "Unexpected note after key ${key}: $($saved.text)" }
            }
            foreach ($choice in 'latest','draft') {
                Click $x $y
                Wait-Frames $window 450
                Send-Input $window 0x102 ([int][char]'Y') 1
                $cli.Arguments = "note set lab-01 external-$choice --json"
                $write = [Diagnostics.Process]::Start($cli)
                if (!$write.WaitForExit(5000) -or $write.ExitCode) { throw "CLI write failed: $($write.StandardOutput.ReadToEnd())" }
                $write.Dispose()
                Wait-Frames $window 650
                Click 400 105
                Capture "conflict-$choice"
                $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
                if ($saved.text -ne "external-$choice") { throw 'Automatic save overwrote the CLI note' }
                if ($choice -eq 'latest') {
                    Send-Input $window 0x10 0 0
                    Wait-Frames $window 300
                    if ($process.HasExited) { throw 'Closing lost a pending draft' }
                    Click 575 501
                } else { Click 670 491 }
                Capture "resolved-$choice"
                $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
                $expected = if ($choice -eq 'latest') { 'external-latest' } else { 'external-latestY' }
                if ($saved.text -ne $expected) { throw "Unexpected $choice resolution: $($saved.text)" }
            }
            Click $x $y
            Wait-Frames $window 450
            Send-Input $window 0x102 ([int][char]'Z') 1
            # Prevent replacement until the draft has survived a failed close.
            $file = [IO.File]::OpenRead("$root\Fleetop\layout.json")
            try {
                Send-Input $window 0x10 0 0
                Capture failed-close
                if ($process.HasExited) { throw 'Failed save closed the window' }
            } finally { $file.Dispose() }
            Click 680 491
            Capture retried
            $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
            if ($saved.text -ne 'external-latestYZ') { throw "Retry lost draft: $($saved.text)" }
            Click $x $y
            Wait-Frames $window 450
            Send-Input $window 0x102 ([int][char]'Q') 1
            if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000) -or $process.ExitCode) { throw 'Could not exit with an unfinished note' }
            $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
            if ($saved.text -ne 'external-latestYZQ') { throw 'Closing lost the last edit' }
            return
        }
        'draft' {
            # Only offline lab-12 is shown. It recovers into a collapsed group during the edit.
            if ($Mode -eq 'overview') { $x = 166; $y = 314 } else { $x = 230; $y = 339 }
            $null = Move-Pointer $x $y
            Click $x $y
            Capture editing
            if ((Changes before editing 40 310 300 120) -lt 50) { throw 'Note editor did not open' }
            Send-Input $window 0x102 ([int][char]'X') 1
            Copy-Item "$root\lab-01.sample" "$root\lab-12.sample"
            # Hosts reconnect every 30 seconds.
            for ($i = 0; $i -lt 35 -and !$saved; $i++) {
                Wait-Frames $window 1000
                $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-12'
            }
            Capture recovered
            if ($saved.text -ne 'X') { throw "Draft was lost with its card: $($saved.text)" }
        }
        'select' {
            # The open dashboard follows CLI edits without restarting or reloading.
            foreach ($action in 'hide','unhide') {
                $cli.Arguments = "$action lab-02 --json"
                $edit = [Diagnostics.Process]::Start($cli)
                $result = $edit.StandardOutput.ReadToEnd() | ConvertFrom-Json
                if (!$edit.WaitForExit(5000) -or $edit.ExitCode -or $result.status -ne 'success') { throw "$action failed" }
                $edit.Dispose()
                Capture $action
            }
            $y = if ($Mode -eq 'overview') { 155 } else { 360 }
            if ((Changes before hide 20 $y 630 75) -lt 50 -or (Changes hide unhide 20 $y 630 75) -lt 50) { throw 'Dashboard did not follow visibility edits' }
            # Corner checkboxes appear on hover, then on every card once one is checked.
            # Overview picks lab-04 in the first row. Cards picks lab-03 below lab-02.
            $pick = if ($Mode -eq 'overview') {
                @{ first = 163; x = 655; y = 163; gpus = 'lab-04: GPU2 3'; order = 1,0,3,2 }
            } else {
                @{ first = 173; x = 28; y = 571; gpus = 'lab-03: GPU3 4 9 10'; order = 1,0,2,3 }
            }
            Click 400 105
            $null = Move-Pointer 90 190
            Capture hover
            Click 27 $pick.first
            $null = Move-Pointer 90 ($pick.y + 30)
            Click $pick.x $pick.y
            Capture selected
            # Smoke builds write copied text here instead of the system clipboard.
            $clipboard = "$root\clipboard.txt"
            Remove-Item $clipboard -ErrorAction Ignore
            Click 567 752
            Capture copied
            $copied = Get-Content $clipboard -Raw -ErrorAction Ignore
            if ($copied -ne "Available GPU: lab-01: GPU0 1 2 3 4 5 6 7, $($pick.gpus)") { throw "Unexpected clipboard: $copied" }
            # Keep both picks across replacement and require a reading that
            # could not have come from the old dashboard.
            if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'Duplicate monitoring session' }
            $cli.Arguments = 'daemon restart --json'
            $restart = [Diagnostics.Process]::Start($cli)
            if (!$restart.WaitForExit(10000) -or $restart.ExitCode) { throw 'Restart failed' }
            $restart.Dispose()
            $sample = "$root\lab-01.sample"
            (Get-Content $sample -Raw).Replace('0, NVIDIA H100, 0,', '0, NVIDIA H100, 90,') | Set-Content $sample -Encoding ASCII
            for ($i = 0; $i -lt 12; $i++) {
                Start-Sleep -Milliseconds 250
                Click 567 752
                $copied = Get-Content $clipboard -Raw -ErrorAction Ignore
                if ($copied -eq "Available GPU: lab-01: GPU1 2 3 4 5 6 7, $($pick.gpus)") { break }
            }
            Capture restarted
            if ($i -eq 12) { throw "Selection or readings lost on restart: $copied" }
            Wait-Frames $window 1600
            Click 484 752
            $cli.Arguments = 'alert list --json'
            $list = [Diagnostics.Process]::Start($cli)
            $records = ($list.StandardOutput.ReadToEnd() | ConvertFrom-Json).data.alerts
            if (!$list.WaitForExit(5000) -or $list.ExitCode -or $records.Count -ne 1 -or
                ($records[0].targets -join ',') -ne "lab-01,$($pick.gpus.Split(':')[0])") { throw 'Expected one alert for both picks' }
            $list.Dispose()
            $point = Move-Pointer 90 190
            Send-Input $window 0x204 2 $point
            Send-Input $window 0x205 0 $point
            Wait-Frames $window 300
            Click 150 291
            Capture selected-conditions
            Click 550 259
            Wait-Frames $window 200
            foreach ($ch in 'H100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
            Click 700 430
            Wait-Frames $window 400
            $list = [Diagnostics.Process]::Start($cli)
            $custom = ($list.StandardOutput.ReadToEnd() | ConvertFrom-Json).data.alerts[1]
            if (!$list.WaitForExit(5000) -or $list.ExitCode -or $custom.condition.matching.model -ne 'H100' -or
                ($custom.targets -join ',') -ne ($records[0].targets -join ',')) { throw 'Custom alert lost selected hosts' }
            $list.Dispose()
            # The second pick rides along with lab-01.
            $order = Drag-FirstCard
            if ($order -ne ($aliases[$pick.order + (4..7)] -join ',')) { throw "Unexpected saved order: $order" }
            Send-Input $window 0x100 27 1
            Send-Input $window 0x101 27 1
            Capture cleared
            if ((Changes before selected 400 730 300 40) -lt 50 -or (Changes before cleared 400 730 300 40) -gt 10) { throw 'Selection bar did not show and clear' }
        }
        'drag' {
            $order = Drag-FirstCard
            if ($order -ne ($aliases[1,0,2,3,4,5,6,7] -join ',')) { throw "Unexpected saved order: $order" }
            $height = if ($Mode -eq 'overview') { 65 } else { 170 }
            if ((Changes before preview 40 170 180 $height) -lt 50 -or (Changes preview dropped 40 170 180 $height) -gt 30) { throw 'First card did not move in preview or changed on release' }
        }
    }
    $after = Get-Bounds $window
    if (($after -join ',') -ne ($before -join ',')) { throw "Bounds changed: $before -> $after" }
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
                        for ($i=0; $i -lt 100 -and !(Test-Path "$root\idle"); $i++) { Start-Sleep -Milliseconds 50 }
                        Start-Sleep -Milliseconds 800
                        if ((Test-Path "$root\peek.shown") -or [Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero) -ne [IntPtr]::Zero) { throw 'Early release flashed Peek' }
                        Set-Content "$root\clock" 60 -Encoding ASCII
                        if (!$p.WaitForExit(5000) -or $p.ExitCode) { throw 'Cancelled cold Peek left a resident GUI' }
                        $p.Dispose()
                        # The modifier can already be up by the time the GUI subscribes.
                        Set-Content "$root\modifier-up" 1
                        $p = Start-ColdPeek
                        for ($i=0; $i -lt 50; $i++) {
                            $peek = [Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero)
                            if ($peek -ne [IntPtr]::Zero) { break }
                            Start-Sleep -Milliseconds 100
                        }
                        if ($peek -eq [IntPtr]::Zero -or !(Test-Path "$root\peek.shown")) { throw 'Cold Peek missing' }
                        Wait-Frames $peek 850
                        $window = $peek
                        $shots = "$root\screenshots"
                        $dpi = [Shot]::GetDpiForWindow($peek) / 96.0
                        Save-Frame $peek "$shots\cold.png"
                        if ($Mode -eq 'overview') {
                            $null = Move-InPeek 166 66
                            Capture preview
                            if ((Changes cold preview 130 190 200 80) -lt 100) { throw 'Note preview missing before release' }
                        }
                        Click-InPeek 60 66
                        Capture opened
                        if ((Changes cold opened 700 240 500 150) -lt 300) { throw 'Peek did not open the detail' }
                        Show-FromTray '--release'
                        Remove-Item "$root\modifier-up"
                        Wait-Frames $peek 650
                        if ([Shot]::IsWindowVisible($peek) -or (Test-Path "$root\activations.txt")) { throw 'Cold Peek remained visible or requested focus' }
                        Set-Content "$root\clock" 119 -Encoding ASCII
                        Start-Sleep -Milliseconds 150
                        Show-FromTray '--press'
                        Wait-Frames $peek 850
                        Set-Content "$root\clock" 120 -Encoding ASCII
                        Capture warm
                        if ($p.HasExited -or ![Shot]::IsWindowVisible($peek) -or (Get-Content "$root\gui.pid") -ne $p.Id) { throw 'Peek did not reuse the window and process' }
                        if ((Changes cold warm 200 160 1000 250) -gt 50) { throw 'Warm Peek did not start at the cards' }
                        Edit-PeekNote 'X'
                        Capture editing
                        Show-FromTray '--release'
                        Wait-Frames $peek 650
                        Set-Content "$root\clock" 179 -Encoding ASCII
                        if ($p.WaitForExit(200)) { throw 'Repeat Peek did not reset expiry' }
                        Set-Content "$root\clock" 180 -Encoding ASCII
                        if (!$p.WaitForExit(5000) -or $p.ExitCode) { throw 'Idle GUI did not exit' }
                        $saved = (Get-Content "$root\Fleetop\layout.json" -Raw | ConvertFrom-Json).notes.'lab-01'
                        if ($saved.text -ne ($notes['lab-01'].text + 'X')) { throw 'Expiry lost the note draft' }
                        $p.Dispose()
                        $p = Start-ColdPeek
                        Start-Sleep -Milliseconds 200
                        $window = [Shot]::OtherVisibleWindow($p.Id, [IntPtr]::Zero)
                        Capture fresh
                        if (@(Get-Content "$root\lab-01.sessions").Count -ne 1) { throw 'GUI churn restarted monitoring' }
                        Edit-PeekNote 'Y'
                        $lock = [IO.File]::OpenRead("$root\Fleetop\layout.json")
                        try {
                            Show-FromTray '--release'
                            Wait-Frames $window 650
                            Set-Content "$root\clock" 240 -Encoding ASCII
                            if ($p.WaitForExit(500)) { throw 'Expiry discarded an unsaved draft' }
                        } finally { $lock.Dispose() }
                        Show-FromTray '--press'
                        Wait-Frames $window 850
                        Capture retry
                        Show-FromTray '--release'
                        Show-FromTray '--press'
                        Wait-Frames $window 650
                        Set-Content "$root\clock" 300 -Encoding ASCII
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
