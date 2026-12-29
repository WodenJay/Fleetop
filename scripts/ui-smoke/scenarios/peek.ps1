Assert-OneActivationRequest $window 'startup'
foreach ($state in 'minimized','minimized-keep','inactive','active','interrupted','keep','settings','detail','tray') {
    $keeps = $state -in 'minimized-keep','keep','settings','detail'
    if ($state -eq 'settings') {
        Open-Settings
        Capture settings
    }
    if ($state -eq 'keep') {
        Select-FirstCard
        $null = Move-Pointer 600 60
        Capture picked
    }
    if ($state -eq 'minimized-keep') { Set-Content "$root\taskbar-button" 1 }
    if ($state -like 'minimized*') {
        [void][Shot]::ShowWindow($window,7) # SW_SHOWMINNOACTIVE
        if (![Shot]::IsIconic($window)) { throw 'Fixture did not minimize' }
    }
    # Simulate activation only inside the fixture, never take desktop focus.
    if ($state -eq 'active') { Send-Input $window 0x006 1 0 }
    Show-FromTray '--press'
    Start-Sleep -Milliseconds 600
    $peek = [Shot]::OtherVisibleWindow($process.Id, $window)
    if ($peek -eq [IntPtr]::Zero) { throw "Peek window missing ($state)" }
    Wait-Frames $peek 650
    Save-Frame $peek "$shots\peek-$state.png"
    if ([Shot]::IsWindowVisible($window)) { throw "Main window still visible during Peek ($state)" }
    if ($state -eq 'minimized-keep') { Remove-Item "$root\taskbar-button" }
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
    if ($state -like 'minimized*') {
        if ([Shot]::IsIconic($window)) { throw "Main window still minimized ($state)" }
        Assert-OriginalBounds
    }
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
        Close-Settings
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
Assert-OriginalBounds
