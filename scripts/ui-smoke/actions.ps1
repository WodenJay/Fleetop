# Coordinates are in logical pixels on the 1100 x 800 fixture.
function Open-Settings { Click 968 24 }
function Close-Settings { Click 48 102 }
function Open-Search {
    # The hidden-host menu takes 100dp unless the fixture omits lab-08.
    if ($Scenario -in 'filters','users') { Click 941 24 } else { Click 841 24 }
}
function Switch-Login { Click 1058 216 }
function Switch-CpuMonitoring { Click 1058 516 }
function Switch-GpuMonitoring { Click 1058 575 }
function Click-DashboardSpace { Click 400 105 }
function Get-FirstCardCorner { if ($Mode -eq 'overview') { 163 } else { 173 } }
function Select-FirstCard { Click 27 (Get-FirstCardCorner) }
function Copy-Selection { Click 567 752 }
function Get-FirstNotePosition {
    if ($Mode -eq 'overview') { 166,180 } else { 995,201 }
}
function Open-FirstCardAlert {
    $point = Move-Pointer 90 190
    Send-Input $window 0x204 2 $point
    Send-Input $window 0x205 0 $point
    Wait-Frames $window 300
    Click 150 291
}
function Focus-AlertCondition { Click 550 259 }
function Confirm-Alert { Click 700 430 }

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

function Assert-OriginalBounds {
    $after = Get-Bounds $window
    if (($after -join ',') -ne ($before -join ',')) { throw "Bounds changed: $before -> $after" }
}
