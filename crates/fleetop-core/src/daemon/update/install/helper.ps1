$ErrorActionPreference = 'Stop'
$path = $env:FLEETOP_HELPER
$env:FLEETOP_HELPER = $null
$start = [Diagnostics.ProcessStartInfo]::new($path, '--fleetop-install')
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$process = [Diagnostics.Process]::Start($start)
$process.WaitForExit()
$code = $process.ExitCode
$process.Dispose()
# The installer cannot delete its own running image. Never remove a retained backup.
[IO.File]::Delete($path)
$work = [IO.Path]::GetDirectoryName($path)
# A watch can keep the retired CLI mapped until the terminal command ends.
$retired = [IO.Path]::Combine($work, 'retired')
while ([IO.File]::Exists($retired)) {
    try { [IO.File]::Delete($retired) }
    catch [UnauthorizedAccessException] { Start-Sleep -Seconds 5 }
    catch [IO.IOException] { Start-Sleep -Seconds 5 }
}
if (![IO.Directory]::GetFileSystemEntries($work).Length) { [IO.Directory]::Delete($work) }
exit $code
