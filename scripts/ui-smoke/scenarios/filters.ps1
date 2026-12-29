$top = if ($Mode -eq 'overview') { 105 } else { 111 }
$corner = Get-FirstCardCorner
Open-Search
Wait-Frames $window 400
foreach ($ch in 'a100'.ToCharArray()) { Send-Input $window 0x102 ([int]$ch) 1 }
Capture search
$null = Move-Pointer 90 190
Select-FirstCard
Copy-Selection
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
Copy-Selection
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
Copy-Selection
Capture restored
if ((Changes whole reset 300 53 500 23) -gt 10 -or (Get-Content $clipboard -Raw) -ne 'Available GPU: lab-01: GPU0 1 2 4 5 6 7') { throw 'Reset did not restore whole-card results' }
Assert-OriginalBounds
