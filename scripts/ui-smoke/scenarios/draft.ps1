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
Assert-OriginalBounds
