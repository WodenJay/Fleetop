# Run with Windows PowerShell 5.1. Substitute an in-memory user PATH and local GitHub responses.
$ErrorActionPreference = 'Stop'
class TestEnvironment {
    static [string] $Path = 'C:\existing'
    static [string] GetEnvironmentVariable($name, $scope) { return [TestEnvironment]::Path }
    static [void] SetEnvironmentVariable($name, $value, $scope) { [TestEnvironment]::Path = $value }
}
$root = Join-Path $env:TEMP ([guid]::NewGuid())
$original = $env:LOCALAPPDATA, $env:Path
$latest = 'v1.10.0'
$asset = 'fleetop-cli-v1.10.0-windows-x86_64.zip'
$base = 'https://github.com/WodenJay/Fleetop/releases/download/v1.10.0'
function Invoke-RestMethod($Uri, $OutFile) {
    if ($Uri -ceq 'https://api.github.com/repos/WodenJay/Fleetop/releases/latest') {
        return @{ tag_name = $latest }
    }
    if ($Uri -cne "$base/$asset" -and $Uri -cne "$base/SHA256SUMS") { throw "Unexpected URL $Uri" }
    Copy-Item (Join-Path $root ($Uri.Split('/')[-1])) $OutFile
}
try {
    $env:LOCALAPPDATA = (New-Item -ItemType Directory $root).FullName
    $bin = Join-Path $env:LOCALAPPDATA 'Fleetop\bin'
    $installer = (Get-Content -Raw "$PSScriptRoot/install.ps1").Replace('[Environment]::', '[TestEnvironment]::')
    Add-Type -OutputAssembly "$root/fleetop.exe" -OutputType WindowsApplication -TypeDefinition @'
using System;
using System.IO;
class Stub {
    static int Main(string[] args) {
        string dir = AppDomain.CurrentDomain.BaseDirectory;
        if (args[0] == "--version") Console.WriteLine("fleetop " + File.ReadAllText(Path.Combine(dir, "version")));
        else if (args[0] == "--register-install") File.AppendAllText(Path.Combine(dir, "calls"), "x");
        else if (args[0] == "--wait") Console.ReadLine();
        else return 1;
        return 0;
    }
}
'@
    Compress-Archive "$root/fleetop.exe" "$root/$asset"
    $hash = (Get-FileHash "$root/$asset").Hash.ToLowerInvariant()
    $entry = "$hash  $asset"
    foreach ($invalid in "$entry.other", "$entry`n$entry", (('0' * 64) + "  $asset")) {
        $invalid | Set-Content -Encoding Ascii "$root/SHA256SUMS"
        try {
            $installer | Invoke-Expression
            throw 'Accepted invalid checksums'
        } catch {
            if ($_.Exception.Message -notmatch 'SHA256SUMS|Checksum mismatch') { throw }
        }
        if (Test-Path "$bin/fleetop.exe") { throw 'Installed unverified archive' }
    }
    $entry | Set-Content -Encoding Ascii "$root/SHA256SUMS"
    $installer | Invoke-Expression
    if ((Get-Content "$bin/calls") -ne 'x' -or [TestEnvironment]::Path -ne "$bin;C:\existing" -or
        $env:Path -ne "$bin;$($original[1])") { throw 'Expected registration and user/session PATH' }
    Set-Content "$bin/version" '1.9.0' -Encoding Ascii
    $start = New-Object Diagnostics.ProcessStartInfo("$bin/fleetop.exe", '--wait')
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $running = [Diagnostics.Process]::Start($start)
    try {
        $installer | Invoke-Expression
        if ($running.HasExited) { throw 'Upgrade stopped the running CLI' }
    } finally {
        $running.StandardInput.Close()
        $running.WaitForExit()
        $running.Dispose()
    }
    Remove-Item "$root/$asset"
    foreach ($version in '1.10.0', '1.11.0') {
        Set-Content "$bin/version" $version -Encoding Ascii
        $installer | Invoke-Expression
    }
    $latest = 'v1.0.0'
    Set-Content "$bin/version" '1.0.0' -Encoding Ascii
    $installer | Invoke-Expression
    if ((Get-Content "$bin/calls") -ne 'xxxx' -or [TestEnvironment]::Path -ne "$bin;C:\existing") {
        throw 'Expected registration without reinstalling or duplicating PATH'
    }
} finally {
    $env:LOCALAPPDATA, $env:Path = $original
    Remove-Item -Recurse -Force $root
}
