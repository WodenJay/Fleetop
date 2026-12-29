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
Open-Search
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
Assert-OriginalBounds
