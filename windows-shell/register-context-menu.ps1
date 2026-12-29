param(
    [Parameter(Mandatory = $false)]
    [string]$ExePath = ""
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $candidates = @(
        (Join-Path $PSScriptRoot "..\target\release\diamond-shiftdeck.exe"),
        (Join-Path $PSScriptRoot "..\target\debug\diamond-shiftdeck.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) {
            $ExePath = (Resolve-Path $c).Path
            break
        }
    }
}

if ([string]::IsNullOrWhiteSpace($ExePath) -or -not (Test-Path $ExePath)) {
    throw "Eseguibile diamond-shiftdeck.exe non trovato. Compila prima il progetto o passa -ExePath."
}

$extensions = @(".pdf", ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff", ".mp4", ".mov", ".mkv", ".webm")

# Dedicated "Apri e annota PDF" verb FIRST for .pdf files
$pdfOpenKey = "HKCU:\Software\Classes\SystemFileAssociations\.pdf\shell\01_DiamondShiftDeckOpen"
New-Item -Path "$pdfOpenKey\command" -Force | Out-Null
Set-ItemProperty -Path $pdfOpenKey -Name "(Default)" -Value "Apri e annota con Diamond ShiftDeck"
Set-ItemProperty -Path $pdfOpenKey -Name "Icon" -Value "`"$ExePath`",0"
Set-ItemProperty -Path "$pdfOpenKey\command" -Name "(Default)" -Value "`"$ExePath`" `"%1`""
Remove-Item -Path "HKCU:\Software\Classes\SystemFileAssociations\.pdf\shell\DiamondShiftDeckOpen" -Recurse -Force -ErrorAction SilentlyContinue

# Per-user HKCU Explorer verb registration (no UAC required).
foreach ($ext in $extensions) {
    $baseKey = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\02_DiamondShiftDeckConvert"
    New-Item -Path "$baseKey\command" -Force | Out-Null
    Set-ItemProperty -Path $baseKey -Name "(Default)" -Value "Converti con Diamond ShiftDeck"
    Set-ItemProperty -Path $baseKey -Name "Icon" -Value "`"$ExePath`",0"
    Set-ItemProperty -Path $baseKey -Name "MultiSelectModel" -Value "Player"
    Set-ItemProperty -Path "$baseKey\command" -Name "(Default)" -Value "`"$ExePath`" --quick-convert `"%1`""
    Remove-Item -Path "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\DiamondShiftDeckConvert" -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "Menu contestuale di Diamond ShiftDeck registrato per l'utente corrente."
Write-Host "Percorso eseguibile: $ExePath"
