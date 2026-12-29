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
