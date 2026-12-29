# Installs an .msi without any window and fails with a readable message. Needs administrator rights.
param([Parameter(Mandatory = $true)][string]$Msi)

$log = Join-Path $env:TEMP "shiftdeck-install.log"
$path = (Resolve-Path $Msi).Path
$process = Start-Process msiexec.exe -Wait -PassThru -ArgumentList "/i `"$path`" /qn /norestart /l*v `"$log`""
if ($process.ExitCode -ne 0) {
    Get-Content $log -Tail 60
    Write-Host "::error::msiexec failed with code $($process.ExitCode)"
    exit 1
}
