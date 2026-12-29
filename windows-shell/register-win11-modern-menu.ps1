param(
    [Parameter(Mandatory = $false)]
    [string]$ExternalDir = ""
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($ExternalDir)) {
    $ExternalDir = Join-Path $repoRoot "target\release"
}

$exePath = Join-Path $ExternalDir "diamond-shiftdeck.exe"
$dllPath = Join-Path $ExternalDir "shiftdeck_shell_ext.dll"

if (-not (Test-Path $exePath) -or -not (Test-Path $dllPath)) {
    throw "Compila prima in release (cargo build --workspace --release): mancanti diamond-shiftdeck.exe o shiftdeck_shell_ext.dll in $ExternalDir"
}

# Locate MakeAppx and SignTool from Windows 10/11 SDK
$makeAppx = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
$signTool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName

if (-not $makeAppx -or -not $signTool) {
    throw "Windows SDK (makeappx.exe / signtool.exe) non trovato."
}

# Build clean staging folder for sparse .msix
$stageDir = Join-Path $env:TEMP "DiamondShiftDeck_SparseStage"
if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "Assets") | Out-Null
Copy-Item (Join-Path $PSScriptRoot "AppxManifest.xml") (Join-Path $stageDir "AppxManifest.xml") -Force
Copy-Item (Join-Path $PSScriptRoot "Assets\*.png") (Join-Path $stageDir "Assets\") -Force

$msixPath = Join-Path $ExternalDir "DiamondShiftDeck.Shell.msix"
if (Test-Path $msixPath) { Remove-Item -Force $msixPath }

& $makeAppx pack /d $stageDir /p $msixPath /nv /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makeappx pack fallito" }

# Create or reuse local self-signed certificate for CN=DiamondShiftDeck
$cert = Get-ChildItem Cert:\CurrentUser\My |
    Where-Object { $_.Subject -eq "CN=DiamondShiftDeck" -and $_.NotAfter -gt (Get-Date).AddDays(7) } |
    Select-Object -First 1

if (-not $cert) {
    $cert = New-SelfSignedCertificate `
        -Type Custom `
        -Subject "CN=DiamondShiftDeck" `
        -KeyUsage DigitalSignature `
        -FriendlyName "Diamond ShiftDeck Local Shell Signing" `
        -CertStoreLocation "Cert:\CurrentUser\My" `
        -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
}

$cerPath = Join-Path $ExternalDir "DiamondShiftDeck.Local.cer"
Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null

# Trust local certificate so Windows 11 accepts the signed MSIX Sparse Package
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if ($isAdmin) {
    Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\LocalMachine\TrustedPeople" | Out-Null
    Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\LocalMachine\Root" | Out-Null
} else {
    Write-Host "Richiedo elevazione UAC per rendere attendibile il certificato locale DiamondShiftDeck..."
    $safeCerPath = $cerPath.Replace("'", "''")
    $trustCmd = "Import-Certificate -FilePath '$safeCerPath' -CertStoreLocation 'Cert:\LocalMachine\TrustedPeople'; Import-Certificate -FilePath '$safeCerPath' -CertStoreLocation 'Cert:\LocalMachine\Root'"
    Start-Process powershell -Verb RunAs -Wait -ArgumentList "-NoProfile -ExecutionPolicy Bypass -Command `"$trustCmd`""
}

# Sign the sparse MSIX package
& $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $msixPath | Out-Null
if ($LASTEXITCODE -ne 0) { throw "signtool fallito" }

# Remove previous registration if present, then register Sparse Package pointing to ExternalDir
Get-AppxPackage -Name "DiamondShiftDeck.Shell" -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue
Add-AppxPackage -Path $msixPath -ExternalLocation $ExternalDir

# Also ensure classic HKCU fallback points to the standalone release executable
& (Join-Path $PSScriptRoot "register-context-menu.ps1") -ExePath $exePath

Write-Host ""
Write-Host "Menu contestuale MODERNO di Windows 11 registrato con successo!" -ForegroundColor Green
Write-Host "Percorso standalone: $exePath"
Write-Host "Se Esplora File non mostra subito la voce, riavvia explorer.exe o riapri una cartella."
