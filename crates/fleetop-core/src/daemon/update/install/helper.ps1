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
if (![IO.Directory]::GetFileSystemEntries($work).Length) { [IO.Directory]::Delete($work) }
exit $code
