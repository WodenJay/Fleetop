Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class Shot {
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int command);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int height,bool repaint);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, [Out] int[] rect);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,int w,int l);
    [DllImport("user32.dll")] public static extern bool RedrawWindow(IntPtr h,IntPtr rect,IntPtr region,uint flags);
    [DllImport("user32.dll")] static extern IntPtr FindWindowEx(IntPtr parent,IntPtr after,string cls,string title);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out int pid);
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
        if ($script:lastClick.handle -eq $handle) { $script:lastClick.frame = $file }
    } finally { $bitmap.Dispose() }
}

function Send-Input($handle, $msg, $w, $l) {
    if ($msg -in 0x201,0x204) {
        $bounds = Get-Bounds $handle
        $keys = [ordered]@{ Shift=16; Ctrl=17; Alt=18; LeftWin=91; RightWin=92 }
        $modifiers = foreach ($key in $keys.Keys) {
            if ([Shot]::GetAsyncKeyState($keys[$key]) -lt 0) { $key }
        }
        $script:lastClick = @{
            handle = $handle
            x = $l -band 0xffff; y = $l -shr 16
            width = $bounds[2]; height = $bounds[3]
            dpi = [Shot]::GetDpiForWindow($handle)
            modifiers = @($modifiers) -join ','
        }
    }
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

# Prefer the frame used by the assertion, even if the window has since closed.
function Save-ClickFailure {
    $click = $script:lastClick
    if (!$click) { return }
    $shots = "$root\screenshots"
    $summary = "$Mode $Scenario last click (px): $($click.x),$($click.y); window $($click.width)x$($click.height); DPI $($click.dpi); modifiers [$($click.modifiers)]"
    Write-Warning $summary
    Set-Content "$shots\failure.txt" $summary
    if (!$click.frame) {
        [int]$ownerId = 0
        [void][Shot]::GetWindowThreadProcessId($click.handle, [ref]$ownerId)
        if (!$ownerId -or (Get-Process -Id $ownerId).Path -ne "$root\fleetop-gui.exe") { return }
        Save-Frame $click.handle "$shots\last-window.png"
    }
    $image = [Drawing.Bitmap]::new($click.frame)
    try {
        $g = [Drawing.Graphics]::FromImage($image)
        try {
            $x,$y = $click.x,$click.y
            $g.DrawEllipse([Drawing.Pens]::Red, $x-12, $y-12, 24, 24)
            $g.DrawLine([Drawing.Pens]::Red, $x-18, $y, $x+18, $y)
            $g.DrawLine([Drawing.Pens]::Red, $x, $y-18, $x, $y+18)
        } finally { $g.Dispose() }
        $image.Save("$shots\failure.png", [Drawing.Imaging.ImageFormat]::Png)
    } finally { $image.Dispose() }
}
