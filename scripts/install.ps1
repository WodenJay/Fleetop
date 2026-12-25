& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
        throw 'Fleetop requires x64 Windows.'
    }
    $bin = Join-Path $env:LOCALAPPDATA 'Fleetop\bin'
    $exe = Join-Path $bin 'fleetop.exe'
    function Invoke-Fleetop($argument) {
        $start = New-Object System.Diagnostics.ProcessStartInfo($exe, $argument)
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardOutput = $true
        $process = [Diagnostics.Process]::Start($start)
        try {
            $output = $process.StandardOutput.ReadToEnd().Trim()
            $process.WaitForExit()
            if ($process.ExitCode -ne 0) { throw "fleetop $argument failed." }
            return $output
        } finally { $process.Dispose() }
    }

    $tag = (Invoke-RestMethod -Uri 'https://api.github.com/repos/WodenJay/Fleetop/releases/latest').tag_name
    if ($tag -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+$') { throw 'Invalid Fleetop release tag.' }
    function Install-Fleetop($temp) {
        $base = "https://github.com/WodenJay/Fleetop/releases/download/$tag"
        $asset = "fleetop-cli-$tag-windows-x86_64.zip"
        Invoke-RestMethod -Uri "$base/SHA256SUMS" -OutFile "$temp/SHA256SUMS"
        $pattern = '^[a-fA-F0-9]{64}  ' + [regex]::Escape($asset) + '$'
        $entries = @(Get-Content -LiteralPath "$temp/SHA256SUMS" | Where-Object { $_ -cmatch $pattern })
        if ($entries.Count -ne 1) { throw "Expected one SHA256SUMS entry for $asset." }
        $zip = "$temp/$asset"
        Invoke-RestMethod -Uri "$base/$asset" -OutFile $zip
        if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $entries[0].Substring(0, 64)) {
            throw "Checksum mismatch for $asset."
        }
        Expand-Archive -LiteralPath $zip -DestinationPath $temp
        # Windows permits renaming a running executable but not overwriting it.
        $backup = "$exe.$([guid]::NewGuid().ToString('N')).old"
        if ($installed) { [IO.File]::Move($exe, $backup) }
        try {
            [IO.File]::Move("$temp/fleetop.exe", $exe)
        } catch {
            if ($installed) { [IO.File]::Move($backup, $exe) }
            throw
        }
    }

    $installed = $null
    if (Test-Path -LiteralPath $exe) {
        if ((Invoke-Fleetop '--version') -cnotmatch '^fleetop ([0-9]+\.[0-9]+\.[0-9]+)$') {
            throw "Cannot determine the installed version of $exe."
        }
        $installed = [version]$Matches[1]
    }
    if ($installed -lt [version]$tag.Substring(1)) {
        [IO.Directory]::CreateDirectory($bin) | Out-Null
        $temp = Join-Path $bin ([guid]::NewGuid())
        New-Item -ItemType Directory -Path $temp | Out-Null
        try { Install-Fleetop $temp } finally { Remove-Item -LiteralPath $temp -Recurse -Force }
    }

    # Locked backups can be removed on a later run.
    Get-ChildItem -LiteralPath $bin -Filter 'fleetop.exe.*.old' -File |
        Where-Object { $_.Name -match '^fleetop\.exe\.[0-9a-f]{32}\.old$' } |
        Remove-Item -ErrorAction SilentlyContinue
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $bin) {
        [Environment]::SetEnvironmentVariable('Path', "$bin;$userPath".TrimEnd(';'), 'User')
    }
    if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }
    # The first standalone CLI release predates installation registration.
    if ($tag -ne 'v1.0.0' -or $installed -gt [version]'1.0.0') {
        Invoke-Fleetop '--register-install'
    }
    Write-Host "Fleetop CLI installed at $exe"
}
