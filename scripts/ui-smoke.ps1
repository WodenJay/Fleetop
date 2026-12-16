# Run in a Windows desktop session: powershell.exe -NoProfile -File scripts/ui-smoke.ps1 [-Mode cards]
param([ValidateSet('overview','cards')][string]$Mode = 'overview')
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
$target = Join-Path $repo 'target'
& cargo build --locked --manifest-path "$repo\Cargo.toml" --target-dir $target --bin fleetop
if ($LASTEXITCODE) { throw 'Fleetop build failed' }

$root = "$target\ui-smoke\$Mode-$([DateTime]::Now.ToString('yyyyMMdd-HHmmss-fff'))"
New-Item -ItemType Directory -Path "$root\.ssh", "$root\Fleetop", "$root\screenshots" | Out-Null
Write-Output $root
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
    $frame + '@fleetop:gpu-status 0' + '@fleetop:process' + $rows + '@fleetop:end' |
        Set-Content "$root\$($aliases[$n-1]).sample" -Encoding ASCII
}

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class Shot {
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int height,bool repaint);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);
}
'@
[void][Shot]::SetThreadDpiAwarenessContext([IntPtr](-4))
function Save-Window($process, $width, $file) {
    $handle = $process.MainWindowHandle
    $dpi = [Shot]::GetDpiForWindow($handle) / 96.0
    $w = [int]($width * $dpi)
    $h = [int](800 * $dpi)
    if (![Shot]::MoveWindow($handle,10,10,$w,$h,$true)) { throw 'Resize failed' }
    Start-Sleep -Milliseconds 1500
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

$start = [Diagnostics.ProcessStartInfo]::new("$target\debug\fleetop.exe", '--ui-smoke')
$start.UseShellExecute = $false
$start.WorkingDirectory = $root
$start.EnvironmentVariables.Remove('FLEETOP_RESTART_DIR')
foreach ($theme in 'fleetop-dark','fleetop-light','nord','catppuccin-latte') {
    foreach ($scale in 'normal','large') {
        @{
            mode = $Mode.ToLowerInvariant(); theme = $theme; scale = $scale
            groups = @(@{name='Training'; aliases=$aliases[0..7]}, @{name='Research'; aliases=$aliases[8..11]})
            hidden = @('lab-08'); names = @{'lab-03'='long-training-node-03'}
        } | ConvertTo-Json -Depth 5 | Set-Content "$root\Fleetop\layout.json" -Encoding ASCII
        $p = [Diagnostics.Process]::Start($start)
        try {
            for ($i = 0; $i -lt 75; $i++) {
                $p.Refresh()
                if ($p.HasExited) { throw 'Fleetop exited before opening a window' }
                if ($p.MainWindowTitle -eq 'Fleetop') { break }
                Start-Sleep -Milliseconds 200
            }
            if ($p.MainWindowTitle -ne 'Fleetop') { throw 'No Fleetop window' }
            Save-Window $p 1100 "$root\screenshots\$theme-$scale-wide.png"
            Save-Window $p 440 "$root\screenshots\$theme-$scale-narrow.png"
        } finally {
            if (!$p.HasExited -and (!$p.CloseMainWindow() -or !$p.WaitForExit(5000))) { $p.Kill() }
            $p.Dispose()
        }
    }
}
