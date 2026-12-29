$ErrorActionPreference = "SilentlyContinue"

$extensions = @(".pdf", ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff", ".mp4", ".mov", ".mkv", ".webm")

foreach ($ext in $extensions) {
    Remove-Item -Path "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\DiamondShiftDeckConvert" -Recurse -Force
    Remove-Item -Path "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\02_DiamondShiftDeckConvert" -Recurse -Force
}
Remove-Item -Path "HKCU:\Software\Classes\SystemFileAssociations\.pdf\shell\DiamondShiftDeckOpen" -Recurse -Force
Remove-Item -Path "HKCU:\Software\Classes\SystemFileAssociations\.pdf\shell\01_DiamondShiftDeckOpen" -Recurse -Force

Write-Host "Menu contestuale di Diamond ShiftDeck rimosso."
