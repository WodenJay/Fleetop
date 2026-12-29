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
Assert-OriginalBounds
